//! Single-pointer portrait shell. System swipes start outside the app clip.
//! A foreground app owns its normal input and keeps its state on return home.
use super::*;
use crate::input::KeyEvent;

pub(super) const TOP: f32 = 50.;
const BOTTOM: f32 = 54.;

const KEYS: f32 = 244.;
const HOLD_SECONDS: f64 = 0.46;
const HOME_FILE: &str = "/home/user/.orbita-phone";

/// A saved order is meaningful only for the exact set of home buttons in
/// layout.html. Style edits can change the number of columns independently.
fn defaults(skin: &skin::Skin) -> Vec<usize> {
    skin.phone.iter().chain(&skin.phone_dock).copied().collect()
}

fn profile_header(skin: &skin::Skin) -> String {
    let mut text = format!("orbita-home-v1 {}\n", skin.phone.len());
    for &index in skin.phone.iter().chain(&skin.phone_dock) {
        text.push_str(chrome::LAUNCH[index].key());
        text.push(' ');
    }
    text.push('\n');
    text
}

fn decode_home(skin: &skin::Skin, bytes: &[u8]) -> Option<Vec<usize>> {
    if bytes.len() > 768 {
        return None;
    }
    let text = core::str::from_utf8(bytes).ok()?;
    let mut allowed = defaults(skin);
    let mut add_phone = false;
    let mut add_row = false;
    let mut retire = None;
    let mut migrate_video = None;
    let header = profile_header(skin);
    let keys = if let Some(keys) = text.strip_prefix(&header) {
        keys
    } else {
        // Validate the entire old layout before applying a stock migration.
        // An edited layout may have used any of the same shortcuts in other
        // positions, so a matching number of cells on its own is not enough.
        const MEDIA: &str = "orbita-home-v1 12\nbrowser photos contacts editor calculator downloads monitor packages camera appearance sound network phone files settings about \n";
        const STOCK: &str = "orbita-home-v1 12\nbrowser photos video editor calculator downloads monitor packages camera appearance sound network phone files settings about \n";
        const PREVIOUS: &str = "orbita-home-v1 8\nbrowser photos video editor calculator downloads monitor packages phone files settings about \n";
        // Accept the old Video position only for a recognized stock
        // header. First validate the entire legacy permutation. A saved
        // custom HTML layout containing Video keeps that destination.
        if header == MEDIA {
            let video = chrome::LAUNCH.iter().position(|e| e.key()=="video")?;
            migrate_video=Some((video,allowed[2]));
            allowed[2]=video;
        }
        let base = if header == MEDIA && text.starts_with(STOCK) {
            STOCK
        } else if header == STOCK || header == MEDIA {
            allowed.drain(8..12);
            add_row = true;
            PREVIOUS
        } else {
            header.as_str()
        };
        if let Some(keys) = text.strip_prefix(base) {
            keys
        } else {
            let mut prior = String::from(base);
            let count = if base == PREVIOUS {
                prior = base.replace("packages phone files", "terminal phone files packages");
                let terminal = chrome::LAUNCH.iter().position(|e| e.kind == AppKind::Terminal)?;
                allowed.push(terminal);
                retire = Some(terminal);
                8
            } else {
                skin.phone.len()
            };
            if let Some(keys) = text.strip_prefix(&prior) {
                keys
            } else {
                let &pin = skin.phone_dock.first()?;
                if chrome::LAUNCH[pin].kind != AppKind::Phone { return None; }
                if *allowed.get(count)? != pin { return None; }
                allowed.remove(count);
                add_phone = true;
                text.strip_prefix(&prior.replacen("phone ", "", 1))?
            }
        }
    };
    let mut order = Vec::with_capacity(allowed.len());
    for key in keys.split_ascii_whitespace() {
        let &index = allowed.iter().find(|&&i| chrome::LAUNCH[i].key() == key)?;
        if order.contains(&index) {
            return None;
        }
        order.push(index);
    }
    if order.len() != allowed.len() { return None; }
    if let Some((old,new))=migrate_video {
        *order.iter_mut().find(|entry| **entry==old)?=new;
    }
    if add_phone {
        let count = if add_row { 8 } else { skin.phone.len() };
        order.insert(count, skin.phone_dock[0]);
    }
    if let Some(terminal) = retire {
        let package = skin.phone[7];
        // Keep a custom position for Packages. Only transfer the Terminal
        // position when Packages was left in the original five-item dock.
        if order[10] == package {
            order.remove(10);
            let pos = order.iter().position(|&v| v == terminal)?;
            order[pos] = package;
        } else {
            order.retain(|&v| v != terminal);
        }
    }
    if add_row {
        order.splice(8..8, skin.phone[8..12].iter().copied());
    }
    Some(order)
}

#[derive(Default)]
pub(super) struct Phone {
    pointer: Option<Vec2>,
    handle: handle::Handle,
    customize: customize::Sheet,
    start: Option<(Vec2, f64)>,
    lift_pause: Option<(Vec2, f64, bool)>,
    pub(super) panel: pull::Pull,
    recent: bool,
    search: bool,
    query: crate::ui::TextEdit,
    query_scroll: f32,
    query_index: Option<usize>,
    pub(super) control_scroll: f32,
    dismissing: Option<(u64, f32, crate::anim::Tween)>,
    order: Vec<usize>,
    editing: bool,
    icon_start: Option<(usize, Vec2, f64)>,
    tasks: tasks::Tasks,
    motion: transition::Motion,
    keyboard: bool,
    symbols: bool,
    russian: bool,
    shift: bool,
    caps: bool,
    last_shift: Option<f64>,
    delete_due: Option<f64>,
    space_drag: Option<(f32,bool)>,
}

#[derive(PartialEq, Debug)]
enum Gesture {
    Home,
    Recent,
}

// Ui suppresses the release edge on a cancelled contact. An edge swipe
// must still relinquish its pointer and never commit Home or Recents.
fn lost_contact(ui: &Ui) -> bool {
    ui.input.mouse.is_none()
        || (!ui.left_released() && !ui.input.buttons.has(crate::input::MouseButtons::LEFT))
        || ui.input.touches.iter().any(|t| t.phase == crate::input::TouchPhase::Cancel)
}

impl Phone {
    /// A modem event owns neither a pull gesture nor a contact started
    /// on Home. Keep the layout, scroll offsets and language preferences.
    pub(super) fn interrupt_for_call(&mut self) {
        self.panel = Default::default();
        self.handle = Default::default();
        self.motion = Default::default();
        self.customize = Default::default();
        self.start = None;
        self.lift_pause = None;
        self.icon_start = None;
        self.tasks = Default::default();
        self.dismissing = None;
        self.editing = false;
        self.search = false;
        self.recent = false;
        self.keyboard = false;
        self.delete_due = None;
        self.space_drag = None;
        self.last_shift = None;
    }

    pub(super) fn configure(&mut self, skin: &skin::Skin, sys: &mut dyn SystemPort) {
        self.order = sys
            .read_limited(HOME_FILE, 768)
            .and_then(|raw| decode_home(skin, &raw))
            .unwrap_or_else(|| defaults(skin));
        self.icon_start = None;
        self.editing = false;
    }

    fn save_home(&self, skin: &skin::Skin, sys: &mut dyn SystemPort) -> bool {
        let mut text = profile_header(skin);
        for &i in &self.order {
            text.push_str(chrome::LAUNCH[i].key());
            text.push('\n');
        }
        sys.write_file(HOME_FILE, text.as_bytes()).is_ok()
    }

    fn gesture(&mut self, ui: &Ui) -> Option<Gesture> {
        if self.start.is_some() && lost_contact(ui) {
            self.start = None;
            self.icon_start = None;
            self.lift_pause = None;
            return None;
        }
        let screen = ui.screen();
        if ui.left_pressed() {
            self.start = screen.contains(ui.mouse).then_some((ui.mouse, ui.now));
            self.lift_pause = None;
        }
        // Recents requires a real stationary hold *after* lifting the app.
        // Input queued behind a slow scanout still represents a single swipe.
        let near = |p: Vec2| (ui.mouse.x - p.x).abs() < 10. && (ui.mouse.y - p.y).abs() < 10.;
        if !ui.left_released() {
            if let Some((start, _)) = self.start
                && start.y >= screen.h - BOTTOM
                && start.y - ui.mouse.y > 54.
                && ui.input.buttons.has(crate::input::MouseButtons::LEFT)
            {
                match &mut self.lift_pause {
                    Some((p, since, ready)) if near(*p) => *ready |= ui.now - *since >= 0.26,
                    _ => self.lift_pause = Some((ui.mouse, ui.now, false)),
                }
            } else {
                self.lift_pause = None;
            }
            return None;
        }
        let paused = self.lift_pause.take().is_some_and(|(p, _, ready)| ready && near(p));
        let (start, time) = self.start.take()?;
        let dy = ui.mouse.y - start.y;
        let dx = (ui.mouse.x - start.x).abs();
        let tap = dx < 12. && dy.abs() < 12.;
        if start.y >= screen.h - BOTTOM {
            if -dy > 54. && -dy > dx {
                return Some(if paused {
                    Gesture::Recent
                } else {
                    Gesture::Home
                });
            }
            if tap && (start.x - screen.center().x).abs() < 78. {
                return Some(if ui.now - time > 0.45 {
                    Gesture::Recent
                } else {
                    Gesture::Home
                });
            }
        }
        None
    }

}

mod keyboard;
mod search;
mod handle;
mod customize;
pub(super) mod pull;
mod panels;
mod widgets;
mod transition;
mod tasks;
mod tiles;

impl Desktop {
    /// Use the single-app portrait shell with a touch keyboard and edge gestures.
    /// The host supplies the viewport and maps tablet coordinates into it.
    pub fn enable_phone(&mut self) {
        if self.phone.is_none() && !self.wallpaper_restored && !self.settings.custom_wallpaper
            && self.settings.wallpaper == Wallpaper::Tide {
            self.settings.wallpaper = Wallpaper::Lumen.variant(self.settings.mode);
        }
        let mut phone = Phone::default();
        phone.configure(&self.skin, self.sys.as_mut());
        self.phone = Some(phone);
        self.ui.touch = true;
        self.welcomed = true;
    }

    /// Show a system panel over the foreground app. The desktop has one
    /// combined center. On a phone the right sheet contains quick controls.
    pub fn show_center(&mut self, controls: bool) {
        if let Some(phone) = &mut self.phone {
            let page = if controls {
                pull::Page::Controls
            } else {
                pull::Page::Notices
            };
            phone.panel.select(page, &self.ui);
        }
        self.center_open = true;
        self.launcher.open = false;
        self.calendar = false;
        self.ui.popup = None;
        self.ui.anims.mark_active();
    }

    pub(super) fn route_panel(&mut self) -> bool {
        let call = self.background_call();
        let Some(phone) = &mut self.phone else {
            return false;
        };
        let held = phone.panel.blocks();
        phone
            .panel
            .update(&mut self.ui, &mut self.center_open, self.skin.style, call);
        if phone.panel.take_clock_tap() && call {
            self.center_open = false;
            self.open(AppKind::Phone,None);
            return true;
        }
        if phone.panel.blocks() {
            phone.start = None;
            phone.icon_start = None;
            phone.tasks.cancel();
            phone.editing = false;
            self.ui.popup = None;
            if !held {
                self.ui.active = None;
            }
        }
        held || phone.panel.blocks()
    }

    pub(super) fn phone_handle(&mut self) {
        if let Some(phone) = &mut self.phone {
            phone.handle.draw(&mut self.ui, self.skin.style);
        }
    }

    pub(super) fn phone_pointer(&mut self) {
        use crate::input::MouseButtons;
        let Some(phone) = &mut self.phone else { return };
        match self.skin.style.phone_pointer {
            skin::PhonePointer::Hidden => return,
            skin::PhonePointer::Cursor => return chrome::cursor(self),
            skin::PhonePointer::Touch => {}
        }
        let ui = &mut self.ui;
        let Some(at) = ui.input.mouse else {
            phone.pointer = None;
            return;
        };
        let pressed = ui.input.buttons.has(MouseButtons::LEFT);
        let moved = phone.pointer.replace(at).is_some_and(|p| p != at);
        let key = id("phone-touch");
        if ui.left_released() || (moved && !pressed) {
            // A mouse in a virtual machine should remain aimable while moving.
            // Never draw a permanent cursor over the phone or animate an idle frame.
            let alpha = if ui.left_released() { 1. } else { 0.58 };
            ui.anims.start(key, alpha, 0., 0.32, Ease::Soft, ui.now);
        }
        let a = if pressed {
            1.
        } else {
            ui.anims.get(key, ui.now).unwrap_or(0.)
        };
        if a <= 0.001 {
            return;
        }
        if !pressed {
            ui.anims.mark_active();
        }
        let size = self.settings.cursor_size * (if pressed { 1. } else { 0.62 + 0.38 * a });
        let r = Rect::new(at.x - size / 2., at.y - size / 2., size, size);
        let ink = if ui.look.accent_cursor {
            ui.theme.accent
        } else {
            Color::WHITE
        };
        ui.layer(u32::MAX, Rect::ZERO);
        ui.p.stroke_rect(r.inset(-1.), size / 2. + 1., 2., Color::BLACK.fade(0.52 * a));
        ui.p.rect_ex(
            r,
            (size / 2.).into(),
            Paint::Solid(ink.fade(0.22 * a)),
            2.,
            ink.fade(a),
        );
    }

    fn phone_status(
        &mut self,
        time: &str,
        top: Rect,
        home: bool,
        bar_ink: Color,
        bar_color: Color,
        title: Option<&str>,
    ) {
        let call = self.background_call();
        let compact = top.w < 365. || chrome::phone_banner_visible(self);
        let margin = if compact { 16. } else { (top.w * 0.091).min(49.) };
        let inset = if compact { 0. } else { (top.w * 0.046).min(24.) };
        let time_rect = Rect::new(margin, 0., 66., TOP);
        let strip = self.phone_strip();
        let bar_bounds = top.inset_xy(inset, 0.);
        let right_rect = strip.frame(bar_bounds);
        if !home {
            self.ui.p.rect(top, 0., Paint::Solid(bar_color));
        }
        let on_wall = home || bar_color.a < 0.50;
        let lumen = on_wall && !self.settings.custom_wallpaper
            && matches!(self.committed_wallpaper(), Wallpaper::Lumen | Wallpaper::LumenDay);
        let top_ink = if lumen {
            if self.committed_wallpaper() == Wallpaper::LumenDay {
                // The top-right edge of the day wallpaper carries a dark
                // arc. Preserve the same status color on both sides.
                self.ui.p.rect(Rect { h:top.h*1.5, ..top }, 0.,
                    Paint::linear(180.,Color::WHITE.fade(0.52),Color::WHITE.fade(0.)));
                Color::rgb_hex(0x061736)
            } else { Color::WHITE }
        } else if on_wall {
            chrome::wallpaper_ink(&self.ui, right_rect).0
        } else {
            bar_ink
        };
        // The live call capsule takes the clock's place, including while
        // expanding a panel. Never paint a second time under it.
        if call {
            let pill = Rect::new(8., 10., 76., TOP - 20.);
            self.ui.p.rect(pill, pill.h * 0.5, Paint::Solid(Color::rgb_hex(0x087F45)));
            let (icon,label) = pill.inset_xy(5.,0.).split_left(18.);
            self.ui.icon(Icon::IPhone,icon.center_box(15.,15.),Color::WHITE);
            self.ui.p.text_in(label,&text::TITLE_SM,time,Color::WHITE,0.5);
        } else {
            if on_wall {
                chrome::wallpaper_label(&mut self.ui, time_rect, &text::TITLE_MD, time);
            } else {
                self.ui.p.text_in(time_rect, &text::TITLE_MD, time, top_ink, 0.5);
            }
            if !self.notices.is_empty() {
                self.ui.p.rect(
                    Rect::new(time_rect.right() - 2., time_rect.center().y - 3., 6., 6.),
                    3., Paint::Solid(top_ink),
                );
            }
        }
        if let Some(title) = title {
            let left = if call { 91. } else { time_rect.right() + 11. };
            let right = bar_bounds.right() - strip.right_width();
            let text = self.ui.p.ellipsize(&text::TITLE_SM, title, (right - left).max(0.));
            let width = self.ui.p.measure(&text::TITLE_SM, &text);
            let x = (top.center().x - width * 0.5).min(right - width).max(left);
            if width > 12. {
                self.ui.p.text_in(Rect::new(x,top.y,width,top.h), &text::TITLE_SM, &text, bar_ink.fade(bar_color.a), 0.5);
            }
        }
        strip.draw(self,bar_bounds,top_ink);
    }

    pub(super) fn cancel_phone_gesture(&mut self) {
        if let Some(p) = &mut self.phone {
            p.start = None;
            p.icon_start = None;
            p.tasks.cancel();
            p.dismissing = None;
            p.pointer = None;
            p.space_drag = None;
            p.delete_due = None;
        }
    }

    pub(super) fn draw_phone(&mut self) {
        let mut phone = self.phone.take().unwrap_or_default();
        let screen = self.ui.screen();
        let t = self.ui.theme;
        let language = self.settings.language;
        let gesture = phone.gesture(&self.ui);
        if matches!(phone.lift_pause, Some((_, _, false))) {
            self.ui.anims.mark_active();
        }
        if self.launcher.open {
            self.launcher.open = false;
            self.set_active_window(None);
            phone.recent = false;
            phone.begin_search();
        }
        if self.ui.input.pressed(Key::Escape) && !self.center_open && self.ui.popup.is_none() {
            phone.search = false;
            phone.recent = false;
            phone.keyboard = false;
        }
        match gesture {
            Some(Gesture::Home | Gesture::Recent) => {
                if gesture == Some(Gesture::Home)
                    && self.ui.look.animations
                    && let Some(id) = self.focused
                {
                    phone.motion.returning(id, self.ui.now, self.skin.style.return_duration * self.ui.anims.speed);
                } else {
                    phone.motion.cancel();
                }
                phone.keyboard = false;
                self.center_open = false;
                phone.search = false;
                phone.icon_start = None;
                phone.tasks.cancel();
                phone.recent = gesture == Some(Gesture::Recent) && self.windows.iter().any(|w| !w.closing);
                if phone.recent {
                    phone.tasks.lifted = self.focused.and_then(|window| phone.motion.recent_origin(window));
                }
                self.set_active_window(None);
                self.ui.focus = None;
            }
            None => {}
        }
        let active = self.focused.and_then(|wid| {
            self.windows
                .iter()
                .position(|w| w.id == wid && !w.closing && !w.minimized)
        });
        if active.is_none() && !phone.search {
            phone.keyboard = false;
        }
        if active.is_some() {
            phone.recent = false;
            phone.search = false;
        }
        if !phone.search && self.ui.focus == Some(id("phone-query")) {
            self.ui.focus = None;
        }
        let cinema = active.is_some_and(|i| {
            let app = &self.windows[i].app;
            app.player_visible() || (self.ui.views.photos.cinema && app.photos().is_some_and(|p| !p.in_library()))
        });
        let dialer = active.is_some_and(|i| matches!(&self.windows[i].app,
            App::Phone(app) if !app.contacts_input() || self.stats.devices.radio.is_some_and(|r| r.call.is_some())));
        if cinema || dialer {
            phone.keyboard = false;
        }
        let mut bar_color = if cinema { Color::BLACK } else {
            active.and_then(|i| self.windows[i].app.tinted_bg(&self.ui)).unwrap_or(t.surface_base)
        };
        // Defer both player strips until its gradient has been painted.
        // The artwork and theme already animate. Retargeting an independent
        // animation for each channel would leave a visible one-frame seam.
        let media = active.filter(|&i| {
            self.skin.style.phone_player_edges && self.windows[i].app.player_visible()
        });
        let browser = active.filter(|&i| matches!(self.windows[i].app, App::Browser(_)));
        let mut bar_ink = if cinema { Color::WHITE } else { t.ink };
        let home = active.is_none() && !phone.recent && !phone.search;
        let search_phase = self.ui.anim(
            id("phone-search-phase"),
            if phone.search { 1. } else { 0. },
            if active.is_some() || phone.recent { 0. } else { self.skin.style.search_duration },
            Ease::Soft,
        );
        let finding = phone.search || search_phase > 0.001;
        let recent_phase = self.ui.anim(
            id("phone-recents-phase"),
            if phone.recent { 1. } else { 0. },
            if active.is_some() || finding || !self.ui.look.animations { 0. }
                else { self.skin.style.recent_duration },
            Ease::Out,
        );
        let browsing = phone.recent || recent_phase > 0.001;
        phone.tasks.visibility(phone.recent);
        let home_margin = self.skin.style.phone_dock_inset.min(screen.h * 0.14);
        let gap = if home && !finding { home_margin } else { BOTTOM };
        let bottom = Rect::new(0., screen.h - gap, screen.w, gap);
        if !home || gesture.is_some() || self.center_open || self.ui.input.pressed(Key::Escape) {
            phone.editing = false;
            phone.icon_start = None;
        }
        // The app viewport stays the same size on both sides of the home
        // gesture. In particular the returning document must not reflow to
        // fill the extra space behind the dock.
        let viewport = Rect::new(0., TOP, screen.w, (screen.h - TOP - BOTTOM).max(1.));
        let full = Rect::new(0., TOP, screen.w, screen.h - TOP - home_margin);
        let entering = active.map(|idx| {
            let drag = phone.start.filter(|(start, _)| start.y >= bottom.y).map(|(start, _)| {
                ((start.y - self.ui.mouse.y) / (screen.h * 0.36)).clamp(0., 1.)
            });
            phone.motion.entering(
                &mut self.ui, viewport, self.windows[idx].id, drag, self.skin.style.lift_cancel_duration,
            )
        });
        let leaving = if home {
            phone.motion.leaving(&mut self.ui, viewport).and_then(|(id, pose)| {
                self.windows.iter().position(|w| w.id == id && !w.closing).map(|idx| (idx, pose))
            })
        } else { None };
        if let Some((idx, _)) = leaving {
            let app = &self.windows[idx].app;
            bar_color = if app.player_visible() { Color::BLACK }
                else { app.tinted_bg(&self.ui).unwrap_or(t.surface_base) };
        }
        let web = browser.or_else(|| leaving.and_then(|(i, _)|
            matches!(self.windows[i].app, App::Browser(_)).then_some(i)));
        // Draw the gesture strip first so it never covers a keyboard
        // toggle. The renderer supplies the new page color after layout.
        if let Some(i) = web && let App::Browser(b) = &self.windows[i].app {
            let (_, bottom) = b.phone_colors(&self.ui);
            bar_color = bottom;
            bar_ink = crate::tokens::on_media(bottom);
        }
        if phone.keyboard {
            bar_color = t.surface_sunken;
            bar_ink = t.ink;
        }
        let grid = entering.or(leaving.map(|(_, pose)| pose))
            .map_or(0., |pose| pose.grid_visibility());
        let bar = if browsing { 0. } else if finding { search_phase } else { 1. - grid };
        self.ui.layer(600, bottom);
        if (!home || leaving.is_some() || finding) && media.is_none() {
            let bottom = if leaving.is_some() {
                Rect::new(0., viewport.bottom(), screen.w, BOTTOM)
            } else { bottom };
            let bar_color = bar_color.fade(bar);
            self.ui.p.rect(bottom, 0., Paint::Solid(bar_color));
        }
        // Keep the home strip quiet. The whole strip still catches upward
        // swipes and a long hold on the handle opens the task switcher.
        let text_input = active.is_some_and(|i| match self.windows[i].app {
            App::Terminal(_) | App::Editor(_) | App::Native(_) => true,
            App::Photos(_) | App::Video(_) => false,
            _ => self.ui.focus.is_some(),
        });
        if !home && !cinema && !dialer && (phone.keyboard || text_input || phone.search) {
            self.ui.p.push_opacity(bar);
            let right = Rect::new(screen.w - 78., bottom.y, 74., BOTTOM);
            if phone.keyboard {
                self.ui
                    .icon(Icon::IChevD, right.center_box(23., 23.), t.accent_text);
            } else {
                let keycap = right.center_box(27.,18.).snap();
                let ink = bar_ink.fade(0.78);
                self.ui.p.stroke_rect(keycap,4.,1.5,ink);
                for line in [4.,8.] {
                    for x in [4.,8.,12.,16.,20.] {
                        self.ui.p.rect(Rect::new(keycap.x+x,keycap.y+line,2.5,2.),0.7,Paint::Solid(ink));
                    }
                }
                self.ui.p.rect(Rect::new(keycap.x+7.,keycap.y+12.,13.,2.),1.,Paint::Solid(ink));
            }
            self.ui.p.pop_opacity();
            if bar > 0.70 && self.ui.interact(id("phone-keys"), right).clicked {
                phone.keyboard = !phone.keyboard;
            }
        }
        let mut area = Rect::new(0., TOP, screen.w, (bottom.y - TOP).max(1.));
        // The home gesture strip never moves underneath a finger. Clip both
        // painting and hit testing to the revealed part of the keyboard.
        let h = KEYS.min(area.h * 0.48);
        if h < 148. {
            phone.keyboard = false;
        }
        let visible = self.ui.anim(
            id("phone-keyboard-height"),
            if phone.keyboard { 1. } else { 0. },
            if finding {
                self.skin.style.search_duration
            } else if cinema || home || phone.recent {
                0.
            } else {
                motion::BASE
            },
            if finding { Ease::Soft } else { Ease::Out },
        );
        if visible > 0.001 && h >= 148. {
            let revealed = h * visible;
            area.h -= revealed;
            self.ui
                .push_clip(Rect::new(0., area.bottom(), area.w, revealed), 0.);
            phone.keyboard(
                &mut self.ui,
                Rect::new(0., area.bottom(), area.w, h),
                self.skin.style,
            );
            self.ui.pop_clip();
        }
        let top = Rect::new(0., 0., screen.w, TOP);
        self.ui.layer(600, top);
        let rtc = self.sys.clock().map(|c| self.settings.local_clock(c));
        let time = rtc
            .map(|c| format!("{:02}:{:02}", c.hour, c.minute))
            .unwrap_or_else(|| {
                format!(
                    "{:02}:{:02}",
                    self.stats.uptime as u64 / 3600,
                    self.stats.uptime as u64 / 60 % 60
                )
            });
        let label = if !home && !browsing && !finding && web.is_none() && !self.ui.root_active() && !phone.panel.visible() && !chrome::phone_banner_visible(self) {
            let filename;
            let title = if let Some(index) = active {
                if self.windows[index].app.photos().is_some_and(|p| p.is_camera()) {
                    language.text("Камера", "Camera")
                } else if self.windows[index].app.photos().is_some_and(|p| !p.in_library()) {
                    ""
                } else if cinema {
                    filename = self.windows[index].app.title_in(language);
                    filename.as_str()
                } else {
                    self.ui.locale.app(self.windows[index].app.kind(), language)
                }
            } else if phone.search {
                language.text("Поиск", "Search")
            } else {
                language.text("Приложения", "Apps")
            };
            Some(
                self.ui
                    .p
                    .ellipsize(&text::TITLE_SM, title, (top.w - 180.).max(20.)),
            )
        } else {
            None
        };
        if media.is_none() && web.is_none() {
            self.phone_status(
                &time, top, (home || browsing) && leaving.is_none(), bar_ink, bar_color.fade(bar), label.as_deref(),
            );
        }
        // A soft-key press is on a different layer from the focused text field.
        // Preserve that field just as a physical keyboard would.
        let keyboard_focus = (self.ui.left_pressed() && self.ui.mouse.y >= area.bottom())
            .then_some(self.ui.focus)
            .flatten();
        let can_customize = home && !finding && !browsing && gesture.is_none() && !self.center_open;
        let level = phone.customize.progress(self, can_customize);
        let held = (level > 0. || phone.customize.open).then(|| self.ui.hold_input());
        // Let the document reach the device edge. The gesture recognizer still
        // owns its strip and the keyboard button always has its own hit area.
        let extend = !phone.keyboard && visible <= 0.001 && !text_input
            && browser.is_some_and(|i| matches!(&self.windows[i].app,
                App::Browser(tab) if tab.paints_gesture_area(&self.ui)));
        if extend {
            self.ui.gesture_inset = bottom.h;
            area.h += bottom.h;
        }
        let clip = if (entering.is_some() || leaving.is_some()) && grid > 0.001 && visible < 0.001 {
            full.union(&area)
        } else { area };
        self.ui.push_clip(clip, 0.);
        self.ui.layer(100, area);
        if let (Some(idx), Some(pose)) = (active, entering) {
            if grid > 0.001 && !phone.motion.resuming() {
                let held = self.ui.hold_input();
                self.phone_grid(&mut phone, &time, rtc, full, grid);
                self.ui.resume_input(held);
            }
            self.phone_window(&mut phone, idx, area, pose, true);
        } else if finding {
            // Draw a retiring grid without dispatching a second touch to it.
            // Keyboard clipping and the dock geometry are independent.
            if search_phase < 0.999 {
                let held = self.ui.hold_input();
                self.ui.p.push_opacity(1. - search_phase);
                self.ui.p.push_transform(full.center(), 1. - 0.045 * search_phase, Vec2::ZERO);
                self.phone_home(&mut phone, &time, rtc, full, false);
                self.ui.p.pop_transform();
                self.ui.p.pop_opacity();
                self.ui.resume_input(held);
            }
            let freeze = (!phone.search).then(|| self.ui.hold_input());
            self.phone_search(&mut phone, area, full, search_phase);
            if let Some(held) = freeze {
                self.ui.resume_input(held);
            }
        } else if browsing {
            // Retiring cards keep sole ownership of the release.
            if !phone.recent {
                let held = self.ui.hold_input();
                self.phone_grid(&mut phone, &time, rtc, full, 1. - recent_phase);
                self.ui.resume_input(held);
            }
            self.phone_recents(&mut phone, viewport, recent_phase);
        } else {
            let opacity = phone.customize.home_opacity();
            if let Some((idx, pose)) = leaving {
                // A tap in the grid can bring this same window to the front.
                // Keep painting it on the tap frame and consume the release
                // only once. A different app gets its own launch from its tile.
                let wid = self.windows[idx].id;
                if grid > 0.001 {
                    self.phone_grid(&mut phone, &time, rtc, full, grid);
                }
                if self.focused.is_none() {
                    self.phone_window(&mut phone, idx, viewport, pose, false);
                } else if self.focused == Some(wid) && let Some(front) = self.focused_index() {
                    let pose = phone.motion.reopen(
                        &mut self.ui, viewport, wid, pose, self.skin.style.launch_duration,
                    );
                    self.phone_window(&mut phone, front, viewport, pose, false);
                }
            } else if opacity > 0.001 {
                if opacity < 1. { self.ui.p.push_opacity(opacity); }
                self.phone_home(&mut phone, &time, rtc, area, true);
                if opacity < 1. { self.ui.p.pop_opacity(); }
            }
            if leaving.is_some() {
                self.ui.anims.mark_active();
            } else if phone.panel.visible() && held.is_none() && !phone.editing {
                self.ui.p.mark_home();
            }
        }
        self.ui.pop_clip();
        self.ui.gesture_inset = 0.;
        if let Some(i) = web && let App::Browser(browser) = &self.windows[i].app {
            let (upper, _) = browser.phone_colors(&self.ui);
            self.phone_status(&time, top, false, crate::tokens::on_media(upper), upper.fade(bar), None);
        }
        if let Some(idx) = media && let App::Video(video) = &self.windows[idx].app {
            let (upper, lower) = video.phone_colors().unwrap_or((bar_color, bar_color));
            self.ui.p.rect(bottom, 0., Paint::Solid(lower.fade(bar)));
            self.phone_status(&time, top, false, crate::tokens::on_media(upper), upper.fade(bar), label.as_deref());
        }
        if let Some(held) = held {
            self.ui.resume_input(held);
            phone.customize.draw(self, level);
        }
        if self.ui.hide_keyboard && phone.keyboard {
            phone.keyboard = false;
            self.ui.anims.mark_active();
        } else if self.ui.show_keyboard && !self.center_open && !phone.keyboard && h >= 148. {
            phone.keyboard = true;
            self.ui.anims.mark_active();
        }
        if let Some(field) = keyboard_focus {
            self.ui.focus = Some(field);
        }
        self.phone = Some(phone);
    }

    fn phone_grid(&mut self, phone: &mut Phone, time: &str, rtc: Option<crate::system::WallClock>,
        full: Rect, opacity: f32)
    {
        self.ui.p.push_opacity(opacity);
        self.ui.p.push_transform(full.center(), 1. + 0.045 * (1. - opacity), Vec2::ZERO);
        self.phone_home(phone, time, rtc, full, true);
        self.ui.p.pop_transform();
        self.ui.p.pop_opacity();
    }

    fn phone_window(&mut self, phone: &mut Phone, idx: usize, mut area: Rect, pose: transition::Pose, front: bool) {
        let held = (!front || pose.scale < 0.80 || phone.motion.resuming()).then(|| self.ui.hold_input());
        let t = self.ui.theme;
        let window = &mut self.windows[idx];
        self.ui.p.push_opacity(pose.opacity);
        self.ui.p.push_transform(area.center(), pose.scale, pose.offset);
        let reveal = pose.reveal(area);
        let edge = ((1. - pose.scale) * 6.).clamp(0., 1.) * self.ui.app_icons.depth;
        if edge > 0.002 {
            self.ui.p.shadow(reveal,pose.corner,crate::gfx::Shadow::new(
                0., 6., 24., -1., Color::rgb_hex(0x000c2c).with_alpha(0.20 * edge)
            ));
        }
        self.ui.p.push_clip(reveal, pose.corner);
        let first = self.ui.p.instance_count();
        self.ui.p.rect(
            area,
            0.,
            Paint::Solid(window.app.tinted_bg(&self.ui).unwrap_or(t.surface_base)),
        );
        self.ui.p.fresh_lenses();
        let mut cx = AppCx {
            ui: &mut self.ui,
            sys: self.sys.as_mut(),
            settings: &mut self.settings,
            stats: &self.stats,
            requests: &mut self.requests,
            focused: front && !self.center_open,
            wid: win_key(window.id, 0),
        };
        if window.app.title_bar_width() > 0. {
            window
                .app
                .title_bar(&mut cx, Rect::new(12., area.y + 4., area.w - 24., 42.));
            area.y += 50.;
            area.h -= 50.;
        }
        if front && self.center_open && self.focused == Some(window.id)
            && let App::Packages(app) = &mut window.app
        {
            app.under_phone_shade(&mut cx, area);
        } else {
            window.app.ui(&mut cx, area);
        }
        if cx.focused && pose.opacity > 0.98 && !cx.settings.redact && !cx.ui.root_active() {
            phone.tasks.present(window.id, first..cx.ui.p.instance_count());
        }
        cx.ui.p.pop_clip();
        if edge > 0.002 {
            cx.ui.p.stroke_rect(reveal, pose.corner, 1. / pose.scale.max(0.1),
                Color::WHITE.with_alpha(0.30 * edge));
        }
        cx.ui.p.pop_transform();
        cx.ui.p.pop_opacity();
        if let Some(held) = held {
            self.ui.resume_input(held);
        }
        if !front {
            self.ui.show_keyboard = false;
            self.ui.hide_keyboard = false;
        }
    }

    fn phone_open(&mut self, phone: &mut Phone, item: usize, from: Vec2) {
        phone.search = false;
        phone.keyboard = false;
        phone.icon_start = None;
        self.ui.focus = None;
        let Some(entry) = chrome::LAUNCH.get(item) else {
            if let Some(id) = self.open_android_review(item) {
                phone.motion.launched(id, from);
            }
            return;
        };
        let current = self
            .windows
            .iter()
            .rev()
            .find(|w| {
                !w.closing
                    && self.phone_app_visible(entry.kind)
                    && w.app.kind() == entry.kind
                    && !(entry.arg.is_none() && w.app.photos().is_some_and(|p| p.is_camera()))
                    && entry
                        .arg
                        .is_none_or(|arg| w.app.session_arg().as_deref() == Some(arg))
            })
            .map(|w| w.id);
        if let Some(wid) = current {
            self.set_minimized(wid, false);
        } else {
            self.open(entry.kind, entry.arg);
        }
        if let Some(id) = self.focused {
            self.ui.anims.start(win_key(id, 1), 0., 1., self.skin.style.launch_duration, Ease::Out, self.ui.now);
            phone.motion.launched(id, from);
        }
    }

    fn phone_app_visible(&self, kind: AppKind) -> bool {
        kind != AppKind::Terminal || self.ui.developer.enabled
    }

    fn phone_home(&mut self, phone: &mut Phone, time: &str, rtc: Option<crate::system::WallClock>, r: Rect, show_find: bool) {
        let t = self.ui.theme;
        let lang = self.settings.language;
        let locale = self.ui.locale.clone();
        let skin = self.skin.style;
        let columns = skin.phone_columns;
        let rows = self.skin.phone.len().div_ceil(columns) as f32;
        let dock_count = self.skin.phone_dock.len();
        let search::Bottom { margin, dock, dock_side, search } = search::Bottom::new(r, skin, dock_count);
        if self.ui.app_icons.depth > 0.002 {
            let ink = crate::Color::rgb_hex(0x000e2d).with_alpha(0.106 * self.ui.app_icons.depth);
            self.ui.p.shadow(
                dock, skin.phone_dock_radius.min(dock.h * 0.42),
                crate::gfx::Shadow::new(0., 4., 16., -2., ink),
            );
        }
        self.ui.lens(
            dock,
            skin.phone_dock_radius.min(dock.h * 0.42),
            t.surface_raised.with_alpha(skin.phone_dock_opacity.unwrap_or(skin.dock_opacity)),
        );
        if let Some((index, origin, start)) = phone.icon_start {
            if !phone.editing {
                if origin.sub(self.ui.mouse).length() >= 15. {
                    phone.icon_start = None;
                } else if self.ui.now - start >= HOLD_SECONDS
                    && self.ui.input.buttons.has(crate::input::MouseButtons::LEFT)
                {
                    if index < phone.order.len() {
                        phone.editing = true;
                    } else {
                        // Only native tiles participate in a saved order.
                        phone.icon_start = None;
                    }
                } else {
                    self.ui.anims.mark_active();
                }
            }
        }
        let mut save = false;
        if phone.editing {
            use crate::ui::{ButtonKind, ButtonSize};
            let width = 126_f32.min((r.w - 78.) / 2.);
            let reset = Rect::new(r.center().x - 28. - width, search.y, width, search.h);
            let done = Rect::new(r.center().x + 28., search.y, width, search.h);
            let plate = reset.union(&done).inset(-7.);
            self.ui.lens(plate,plate.h*0.5,t.surface_base.with_alpha(0.54));
            if self.ui.icon_button(
                id("phone-personalize"), search.center_box(44., 44.), Icon::IPalette, false,
            ).clicked {
                phone.customize.open = true;
                phone.editing = false;
                self.ui.anims.mark_active();
            }
            if self
                .ui
                .button(
                    id("phone-reset"),
                    reset,
                    lang.text("Сбросить", "Reset"),
                    ButtonKind::Neutral,
                    ButtonSize::Lg,
                    None,
                )
                .clicked
            {
                phone.order = defaults(&self.skin);
                save = true;
            }
            if self
                .ui
                .button(
                    id("phone-save"),
                    done,
                    lang.text("Готово", "Done"),
                    ButtonKind::Primary,
                    ButtonSize::Lg,
                    None,
                )
                .clicked
            {
                phone.editing = false;
            }
        } else if show_find {
            let resp = self.ui.interact(id("phone-find"), search);
            let down = self.ui.hover_t(id("phone-find-tint"), resp.down);
            let pill = search.center_box(96. - down * 4., 35. - down * 2.);
            let (ink, wash) = self.find_colors(search);
            self.ui.lens(
                pill,
                pill.h / 2.,
                wash.with_alpha(0.28 + 0.20 * down),
            );
            self.ui.icon(
                Icon::ISearch,
                Rect::new(pill.x + 15., pill.center().y - 8., 16., 16.),
                ink,
            );
            self.ui.p.text_in(
                Rect::new(pill.x + 36., pill.y, pill.w - 39., pill.h),
                &text::LABEL_MD,
                lang.text("Поиск", "Search"),
                ink,
                0.,
            );
            if resp.clicked {
                phone.begin_search();
                self.ui.anims.mark_active();
            }
        }
        // Leave enough usable icon rows even in a small viewport or a
        // custom layout with fewer columns. Hidden widgets release their area.
        let available = (search.y - r.y - 14.).max(0.);
        let headroom = skin.phone_headroom.min((r.h - 610.).max(0.) * 0.12);
        let head = (r.h * skin.widget_height + headroom)
            .min(available * 0.42)
            .min((available - rows * 68.).max(0.));
        let head = if skin.widget_height == 0. { 0. } else { head };
        let pad = headroom.min(head * 0.22);
        let cw = (r.w - 2. * margin) / columns as f32;
        let ch = ((search.y - r.y - head - 14.) / rows).clamp(24., (r.h * skin.phone_row_height).max(24.));
        let preview = phone.customize.preview(r.y, head, ch);
        if preview.hide_widgets < 1. {
            if preview.hide_widgets > 0. {
                self.ui.p.push_opacity(1. - preview.hide_widgets);
            }
            self.phone_widgets(phone, Rect::new(r.x, r.y + pad - preview.lift, r.w, head-pad), time, rtc);
            if preview.hide_widgets > 0. { self.ui.p.pop_opacity(); }
        }
        let side = skin.phone_icon.min(cw * skin.icon_fit).min(cw - 12.).min(ch - 34.).max(22.);
        // Installed APKs only use spare cells. Native positions, drag
        // order, widget area and dock configuration never change.
        let mut apks = [0usize; android_menu::CAPACITY];
        let mut count = 0;
        if !phone.editing && skin.phone_apk_rows > 0 && ch >= 64. {
            self.prepare_android_menu();
            let slots = ((available - head) / ch) as usize;
            let limit = slots.min(rows as usize + skin.phone_apk_rows) * columns;
            self.android_menu.append(&mut apks, &mut count, "");
            count = count.min(limit.saturating_sub(self.skin.phone.len()));
        }
        let occupied_rows = (self.skin.phone.len() + count).div_ceil(columns);
        let occupied = r.y + head + ch * occupied_rows as f32;
        let free = Rect::new(r.x, occupied, r.w, (search.y - occupied).max(0.));
        if !phone.editing && self.ui.hovering(free)
            && let Some((down, time)) = phone.start.filter(|(p, _)| free.contains(*p))
            && down.sub(self.ui.mouse).length() < 12.
        {
            if self.ui.now - time >= HOLD_SECONDS && self.ui.input.buttons.has(crate::input::MouseButtons::LEFT) {
                phone.customize.open = true;
                phone.start = None;
            }
            self.ui.anims.mark_active();
        }
        let mut launch = None;
        let show_names = !self.settings.look.hide_phone_labels && ch >= 64.;
        let labels = self.ui.anim(id("phone-label-ink"), if show_names { 1. } else { 0. },
            0.21, Ease::Soft);
        let dock_cw = (dock.w - margin) / dock_count as f32;
        let mut held = None;
        let grid_items = self.skin.phone.len();
        let fixed = phone.order.len();
        let slot = |idx: usize| {
            if idx >= grid_items && idx < fixed {
                let i = idx - grid_items;
                (Rect::new(dock.x + margin * 0.5 + dock_cw * i as f32, dock.y, dock_cw, dock.h), dock_side)
            } else {
                let idx = if idx >= fixed {grid_items + (idx - fixed)} else {idx};
                (Rect::new(margin + cw * (idx % columns) as f32, r.y + head + ch * (idx / columns) as f32,
                   cw, ch), side)
            }
        };
        let dragging = phone.icon_start.filter(|_| phone.editing).map(|v|v.0);
        let drop_target = dragging.and_then(|_| (0..phone.order.len()).find(|&i| slot(i).0.contains(self.ui.mouse)));
        for idx in 0..fixed + count {
            let is_apk = idx >= fixed;
            let item = if is_apk { apks[idx - fixed] } else { phone.order[idx] };
            let (cell, _) = slot(idx);
            let key = self.android_menu.key(id("phone-icon"), item);
            let resp = self.ui.interact(key, cell);
            if resp.pressed {
                phone.icon_start = Some((idx, self.ui.mouse, self.ui.now));
                self.ui.anims.mark_active();
            }
            let grabbed = phone.icon_start.filter(|(key, _, _)| phone.editing && *key == idx);
            let destination = tiles::preview(idx, dragging, drop_target);
            let pinned = destination >= grid_items && !is_apk;
            let (view,base) = slot(destination);
            let fit = self.ui.app_icons.scale.unwrap_or(1.);
            let size = (base * fit).min(view.w - 7.).min(view.h - if pinned { 8. } else { 31. }).max(18.);
            let offset = if pinned || !show_names { 0. } else { 10. };
            let aim = view.center_box(size, size).translate(Vec2::new(0., -offset));
            if let Some((_, at, _)) = grabbed {
                if let Some(to) = drop_target {
                    let (dest, tile) = slot(to);
                    let dy = if to < grid_items && show_names { -10. } else { 0. };
                    let outline = dest.center_box(tile + 5.,tile + 5.).translate(Vec2::new(0., dy));
                    self.ui.p.rect_ex(outline, (outline.h*0.27).into(),Paint::Solid(t.ink.fade(0.08)),
                        1.5,t.ink.fade(0.42));
                }
                held = Some((idx, item, tiles::lift(&mut self.ui, key, aim, at), size));
                continue;
            }
            let mut icon = tiles::settle(&mut self.ui,key,aim,phone.editing);
            if !pinned { icon.y -= preview.lift; }
            let opacity = preview.opacity(icon.bottom() + if pinned { 0. } else { 28. * labels }, ch);
            if opacity <= 0. { continue; }
            if opacity < 1. { self.ui.p.push_opacity(opacity); }
            let face = crate::apps::icon_pack::pressed(&mut self.ui, key, icon, resp.down);
            self.draw_menu_icon(item, face, size);
            if !pinned && labels > 0.002 {
                if labels < 1. { self.ui.p.push_opacity(labels); }
                let name = self.android_menu.title(item, lang, &locale);
                let mut label = tokens::TextStyle {
                    size: skin.phone_label_size,
                    line: 22.,
                    tracking: -0.2,
                    ..text::LABEL_MD
                };
                let full_width = self.ui.p.measure(&label, name);
                let room = (view.w - 4.).max(12.);
                if full_width > room {
                    label.size = (label.size * room / full_width).max(11.);
                }
                let title = self.ui.p.ellipsize(&label, name, room);
                let label_area = Rect::new(icon.center().x - view.w * 0.5, icon.bottom() + 5., view.w, 23.);
                let wall = self.committed_wallpaper();
                if !self.settings.custom_wallpaper && matches!(wall, Wallpaper::Lumen | Wallpaper::LumenDay) {
                    chrome::uniform_label(&mut self.ui,label_area,&label,&title,wall == Wallpaper::LumenDay);
                } else {
                    chrome::wallpaper_label(&mut self.ui,label_area,&label,&title);
                }
                if labels < 1. { self.ui.p.pop_opacity(); }
            }
            if opacity < 1. { self.ui.p.pop_opacity(); }
            if !phone.editing
                && resp.clicked
                && phone.icon_start
                    .is_some_and(|(key, pos, _)| key == idx && pos.sub(self.ui.mouse).length() < 15.)
            {
                launch = Some((item, face));
            }
        }
        if let Some((idx, item, icon, size)) = held {
            if self.ui.left_released() && let Some(other) = drop_target.filter(|&other| other != idx) {
                phone.order.swap(idx, other);
                save = true;
            }
            self.ui.p.shadow(icon,icon.h*0.27,crate::gfx::Shadow::new(0.,7.,19.,1.,Color::hex(0x020c3048)));
            chrome::launch_icon(self, &chrome::LAUNCH[item], icon, size);
        }
        if self.ui.left_released() {
            phone.icon_start = None;
        }
        if save && !phone.save_home(&self.skin, self.sys.as_mut()) {
            self.notify(Notice::new(
                lang.text("Экран «Домой»", "Home Screen"),
                lang.text(
                    "Раскладка изменена только до перезагрузки",
                    "Layout changed for this session only",
                ),
                Status::Warning,
            ));
        }
        if let Some((item, tile)) = launch {
            self.phone_open(phone, item, tile.center());
            if let Some(id) = self.focused {
                phone.motion.tile(id, tile, skin.icon_radius);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{input::MouseButtons, system::DemoSystem};

    fn input(d: &mut Desktop, xy: (f32, f32), down: bool, dt: f64) {
        let time = d.ui.now + dt;
        d.frame(&FrameInput {
            width: 600,
            height: 1024,
            scale: 1.,
            time,
            mouse: Some(Vec2::new(xy.0, xy.1)),
            buttons: MouseButtons(if down { MouseButtons::LEFT } else { 0 }),
            ..Default::default()
        });
    }
    fn tap(d: &mut Desktop, x: f32, y: f32) {
        input(d, (x, y), false, 0.3);
        input(d, (x, y), true, 0.05);
        input(d, (x, y), false, 0.07);
    }

    #[test]
    fn editing_opens_keyboard_on_touch_and_stays_closed_after_manual_hide() {
        for (width,height) in [(360,640),(320,544),(600,1024)] {
            let mut d=Desktop::new(DemoSystem::boxed());
            d.enable_phone();
            d.settings.look.animations=false;
            d.open(AppKind::Editor,None);
            let tap=|d:&mut Desktop,x:f32,y:f32|{
                for down in [false,true,false] {
                    d.frame(&FrameInput {
                        width,height,scale:1.,time:d.ui.now+0.2,
                        mouse:Some(Vec2::new(x,y)),
                        buttons:MouseButtons(if down{MouseButtons::LEFT}else{0}),
                        ..Default::default()
                    });
                }
            };
            tap(&mut d,63.,159.);
            assert!(d.phone.as_ref().unwrap().keyboard);
            let h=KEYS.min((height as f32-TOP-BOTTOM)*0.48);
            tap(&mut d,15.,height as f32-BOTTOM-h+20.);
            let App::Editor(e)=&d.windows[0].app else {panic!()};
            assert_eq!(e.lines[0],"q");
            tap(&mut d,width as f32-42.,height as f32-20.);
            assert!(!d.phone.as_ref().unwrap().keyboard);
        }
    }

    #[test]
    fn browser_returns_viewport_after_go_and_reopens_keyboard_on_address_tap() {
        let mut d=Desktop::new(DemoSystem::boxed());
        d.enable_phone();
        d.settings.look.animations=false;
        d.open(AppKind::Browser,None);
        tap(&mut d,300.,936.);
        assert!(d.phone.as_ref().unwrap().keyboard);
        d.frame(&FrameInput {
            width:600,height:1024,scale:1.,time:d.ui.now+0.4,
            text:"/home/user/readme.md".into(),..Default::default()
        });
        tap(&mut d,558.,694.);
        assert!(!d.phone.as_ref().unwrap().keyboard);
        assert!(d.ui.focus.is_none());
        tap(&mut d,299.,936.);
        assert!(d.phone.as_ref().unwrap().keyboard);
        tap(&mut d,551.,909.);
        assert!(!d.phone.as_ref().unwrap().keyboard);
    }

    #[test]
    fn portrait_home_keyboard_and_return_keep_terminal_state() {
        let mut d = Desktop::new(DemoSystem::boxed());
        d.ui.developer.enabled = true;
        d.skin.phone[7] = chrome::LAUNCH.iter().position(|e| e.kind == AppKind::Terminal).unwrap();
        d.enable_phone();
        tap(&mut d, 480., 520.);
        let wid = d.focused.unwrap();
        assert_eq!(d.windows[0].app.kind(), AppKind::Terminal);
        tap(&mut d, 552., 997.);
        assert!(d.phone.as_ref().unwrap().keyboard);
        tap(&mut d, 32., 760.);
        let App::Terminal(terminal) = &d.windows[0].app else {
            panic!()
        };
        assert_eq!(terminal.input.text, "q");
        input(&mut d, (300., 990.), true, 0.1);
        input(&mut d, (300., 700.), false, 0.32);
        assert_eq!(d.focused, None);
        tap(&mut d, 480., 520.);
        assert_eq!(d.focused, Some(wid));
        assert_eq!(d.windows.len(), 1);
    }

    #[test]
    fn slow_swipe_goes_home_but_a_deliberate_pause_opens_recents() {
        let mut d = Desktop::new(DemoSystem::boxed());
        d.enable_phone();
        for (hold, resume) in [(false, false), (true, false), (true, true)] {
            d.open(AppKind::Browser, None);
            input(&mut d, (300., 1007.), true, 0.1);
            input(&mut d, (300., 687.), true, 0.74);
            if hold {
                input(&mut d, (303., 688.), true, 0.31);
            }
            input(&mut d, (304., if resume { 470. } else { 686. }), false, 0.71);
            assert_eq!(d.phone.as_ref().unwrap().recent, hold && !resume);
            assert!(d.focused.is_none());
        }
    }

    #[test]
    fn tapping_the_same_tile_during_home_keeps_the_live_window_on_the_release_frame() {
        use crate::ui::MotionPace;
        for pace in [MotionPace::Fast, MotionPace::Calm] {
            let mut d = Desktop::new(DemoSystem::boxed());
            d.enable_phone();
            d.settings.look.motion_pace = pace;
            d.skin.style.return_duration = 0.6;
            d.skin.style.launch_duration = 0.4;
            let icon = (88., 472.);
            tap(&mut d, icon.0, icon.1);
            let wid = d.focused.unwrap();
            assert_eq!(d.windows[0].app.kind(), AppKind::Calculator);
            input(&mut d, icon, false, 0.8);
            input(&mut d, (300., 1009.), true, 0.05);
            input(&mut d, (300., 720.), true, 0.10);
            input(&mut d, (300., 720.), false, 0.02);
            assert!(d.focused.is_none());
            let span = f64::from(0.6 * pace.factor());
            input(&mut d, icon, false, span * 0.12);
            input(&mut d, icon, true, span * 0.21);
            let area = Rect::new(0., TOP, 600., 1024. - TOP - BOTTOM);
            let (owner, at) = d.phone.as_mut().unwrap().motion.leaving(&mut d.ui, area).unwrap();
            assert_eq!(owner, wid);
            assert!(at.scale > 0.2 && at.scale < 0.8);
            // Press and release can arrive in the same timer tick.
            input(&mut d, icon, false, 0.);
            assert_eq!(d.focused, Some(wid));
            assert_eq!(d.windows.len(), 1);
            let pose = |d: &Desktop| d.phone.as_ref().unwrap().motion.recent_origin(wid).unwrap().1;
            assert_eq!(pose(&d), at);
            input(&mut d, icon, false, 0.016);
            assert!(pose(&d).scale > at.scale && pose(&d).scale < 1.);
            input(&mut d, icon, false, 0.8);
            assert_eq!(pose(&d).scale, 1.);
            assert_eq!(pose(&d).offset, Vec2::ZERO);
        }
    }

    #[test]
    fn cancelled_contacts_release_both_edges_without_opening_home_or_the_shade() {
        use crate::input::{Touch, TouchPhase};
        let mut d = Desktop::new(DemoSystem::boxed());
        d.enable_phone();
        let wid = d.open(AppKind::Calculator, None);
        input(&mut d, (180., 440.), false, 1.);
        for (edge, end) in [(1004., 708.), (16., 586.)] {
            let top = edge < TOP;
            for (y, phase) in [
                (edge, TouchPhase::Start),
                (end, TouchPhase::Move),
                (end, TouchPhase::Cancel),
            ] {
                let position = Vec2::new(180., y);
                d.frame(&FrameInput {
                    width: 600,
                    height: 1024,
                    scale: 1.,
                    time: d.ui.now + 0.08,
                    mouse: Some(position),
                    buttons: MouseButtons(MouseButtons::LEFT),
                    touches: alloc::vec![Touch { id: 7, position, phase }],
                    ..Default::default()
                });
                if phase == TouchPhase::Move {
                    let p = d.phone.as_ref().unwrap();
                    if top {
                        assert!(p.panel.progress > 0.5);
                    } else {
                        assert!(p.motion.recent_origin(wid).unwrap().1.scale < 0.9);
                    }
                }
            }
            input(&mut d, (180., end), false, 1.);
            let p = d.phone.as_ref().unwrap();
            assert!(p.start.is_none() && p.lift_pause.is_none());
            assert!(!p.recent && !p.panel.blocks() && !d.center_open);
            assert_eq!(d.focused, Some(wid));
            assert_eq!(p.motion.recent_origin(wid).unwrap().1.scale, 1.);
        }
        input(&mut d, (300., 1007.), true, 0.05);
        input(&mut d, (300., 690.), false, 0.08);
        assert!(d.focused.is_none());
    }

    #[test]
    fn interior_scroll_does_not_trigger_edge_actions_and_long_press_shows_tasks() {
        let mut d = Desktop::new(DemoSystem::boxed());
        d.enable_phone();
        let wid = d.open(AppKind::Browser, None);
        input(&mut d, (200., 405.), true, 0.1);
        input(&mut d, (210., 120.), false, 0.32);
        assert_eq!(d.focused, Some(wid));
        input(&mut d, (300., 990.), true, 0.1);
        input(&mut d, (300., 990.), false, 0.70);
        assert!(d.phone.as_ref().unwrap().recent);
        tap(&mut d, 200., 177.);
        assert_eq!(d.focused, Some(wid));
        input(&mut d, (300., 21.), true, 0.1);
        input(&mut d, (300., 310.), false, 0.15);
        assert!(d.center_open);
    }

    #[test]
    fn style_sheet_edits_live_without_launching_the_icon_below_a_dismissal() {
        let mut d = Desktop::new(DemoSystem::boxed());
        d.enable_phone();
        d.settings.look.animations = false;
        input(&mut d, (260., 700.), false, 0.3);
        input(&mut d, (260., 700.), true, 0.1);
        input(&mut d, (260., 700.), true, 0.6);
        input(&mut d, (260., 700.), false, 0.01);
        assert!(d.phone.as_ref().unwrap().customize.open);
        let scale = d.settings.look.icon_size;
        tap(&mut d, 112., 575.);
        assert!(d.settings.look.hide_phone_labels);
        assert_eq!(d.settings.look.icon_size, scale);
        assert!(d.phone.as_ref().unwrap().customize.open && d.windows.is_empty());
        tap(&mut d, 236., 656.);
        assert_eq!(d.settings.look.icon_style, 5);
        tap(&mut d, 464., 733.);
        assert_eq!(d.settings.look.icon_tone, 2);
        tap(&mut d, 300., 834.);
        assert!((88..=104).contains(&d.settings.look.icon_size));
        tap(&mut d, 110., 365.);
        assert!(!d.phone.as_ref().unwrap().customize.open);
        assert!(d.windows.is_empty());
        tap(&mut d, 110., 365.);
        assert_eq!(d.windows.last().unwrap().app.kind(), AppKind::Browser);
    }

    #[test]
    fn picker_samples_the_wallpaper_and_cancel_keeps_the_selected_color() {
        let mut d = Desktop::new(DemoSystem::boxed());
        d.enable_phone();
        d.settings.look.animations = false;
        d.phone.as_mut().unwrap().customize.open = true;
        input(&mut d, (180., 540.), false, 0.1);
        // 540px wide sheet, first 44px of the title row.
        tap(&mut d, 68., 575.);
        input(&mut d, (200., 200.), false, 0.25);
        assert_eq!(d.phone.as_ref().unwrap().customize.home_opacity(), 0.);
        let original = d.settings.accent;
        input(&mut d, (200., 200.), true, 0.1);
        input(&mut d, (374., 634.), true, 0.21);
        assert_eq!(d.settings.accent, original);
        let source = d.ui.p.frame().bitmap_background.as_ref().unwrap();
        let color = source.cover_color(d.ui.screen(), Vec2::new(374., 634.));
        input(&mut d, (374., 634.), false, 0.1);
        let sample = AccentChoice::from_wallpaper(color);
        assert_eq!(d.settings.accent, sample);
        assert_ne!(sample, original);
        assert!(d.phone.as_ref().unwrap().customize.open);
        tap(&mut d, 68., 575.);
        tap(&mut d, 44., 935.);
        input(&mut d, (260., 620.), false, 0.1);
        assert_eq!(d.settings.accent, sample);
        assert_eq!(d.phone.as_ref().unwrap().customize.home_opacity(), 1.);
        assert!(d.phone.as_ref().unwrap().customize.open);
        assert!(d.windows.is_empty());
    }

    #[test]
    fn style_sheet_drag_and_hidden_handle_do_not_intercept_home_swipes() {
        let mut d = Desktop::new(DemoSystem::boxed());
        d.enable_phone();
        input(&mut d, (100., 720.), false, 0.1);
        d.phone.as_mut().unwrap().customize.open = true;
        input(&mut d, (100., 720.), false, 0.1);
        input(&mut d, (100., 720.), false, 0.5);
        input(&mut d, (300., 558.), true, 0.1);
        input(&mut d, (300., 862.), true, 0.1);
        input(&mut d, (300., 910.), false, 0.08);
        assert!(!d.phone.as_ref().unwrap().customize.open);
        input(&mut d, (300., 910.), false, 0.5);
        assert!(d.windows.is_empty());
        assert!(!d.center_open);
    }

    #[test]
    fn search_on_screen_keyboard_and_swipe_to_dismiss() {
        let mut d = Desktop::new(DemoSystem::boxed());
        d.ui.developer.enabled = true;
        d.enable_phone();
        d.settings.look.animations = false;
        tap(&mut d, 300., 824.);
        assert!(d.phone.as_ref().unwrap().search);
        tap(&mut d, 270., 759.);
        tap(&mut d, 152., 759.);
        assert_eq!(d.phone.as_ref().unwrap().query.text, "te");
        tap(&mut d, 552., 936.);
        let wid = d.focused.unwrap();
        assert_eq!(d.windows.last().unwrap().app.kind(), AppKind::Terminal);
        assert!(!d.phone.as_ref().unwrap().keyboard);
        input(&mut d, (300., 990.), true, 0.1);
        input(&mut d, (300., 990.), false, 0.7);
        input(&mut d, (240., 177.), true, 0.1);
        input(&mut d, (400., 177.), true, 0.1);
        input(&mut d, (494., 177.), false, 0.1);
        // A horizontal drag browses the deck. Only an upward swipe
        // dismisses a card, even if there is just one window.
        assert!(d.windows.iter().any(|w| w.id == wid && !w.closing));
        input(&mut d, (240., 557.), true, 0.1);
        input(&mut d, (241., 433.), true, 0.1);
        input(&mut d, (240., 288.), false, 0.1);
        assert!(d.windows.iter().all(|w| w.id != wid || w.closing));
    }

    #[cfg(feature = "system")]
    #[test]
    fn camera_and_photos_shortcuts_share_one_window_and_select_the_right_view() {
        let mut d = Desktop::new(crate::system::DemoSystem::boxed());
        d.enable_phone();
        let mut phone = d.phone.take().unwrap();
        for key in ["camera", "camera", "photos", "camera", "photos"] {
            let item = chrome::LAUNCH.iter().position(|e| e.key() == key).unwrap();
            d.phone_open(&mut phone, item, Vec2::new(88., 576.));
            assert_eq!(d.windows.len(), 1);
            let App::Photos(p) = &d.windows[0].app else { panic!("wrong app") };
            assert_eq!(p.is_camera(), key == "camera");
        }
    }

    #[cfg(feature = "system")]
    #[test]
    fn android_phone_home_rejects_a_drag_and_only_opens_review_on_a_tap() {
        let mut d = Desktop::new(crate::system::DemoSystem::boxed());
        let apk = include_bytes!("../../../orbita-apk/tests/words/Words.apk");
        let package = orbita_apk::Package::inspect(apk.to_vec()).unwrap();
        d.sys.android_apply(orbita_apk::Operation::Install, &package).unwrap();
        d.enable_phone();
        let order = d.phone.as_ref().unwrap().order.clone();
        input(&mut d, (82.,690.), false, 0.3);
        input(&mut d, (82.,690.), true, 0.1);
        input(&mut d, (108.,690.), true, 0.1);
        input(&mut d, (108.,690.), false, 0.1);
        assert!(d.windows.is_empty());
        tap(&mut d, 82.,690.);
        assert_eq!(d.windows.len(), 1);
        assert_eq!(d.windows[0].app.kind(), AppKind::Packages);
        assert_eq!(d.phone.as_ref().unwrap().order, order);
    }

    #[test]
    fn stock_media_upgrade_keeps_the_entire_permutation_and_legacy_video_shortcuts() {
        let mut stock = skin::Skin::load(&mut *crate::system::DemoSystem::boxed());
        let prior="orbita-home-v1 12\nbrowser photos video editor calculator downloads monitor packages camera appearance sound network phone files settings about \nvideo browser photos editor calculator downloads monitor packages camera appearance sound network phone files settings about\n";
        let order=decode_home(&stock,prior.as_bytes()).unwrap();
        let keys:Vec<_>=order.iter().map(|&i|chrome::LAUNCH[i].key()).collect();
        assert_eq!(&keys[..4], &["contacts","browser","photos","editor"]);
        assert_eq!(order.len(),16);
        assert!(decode_home(&stock,prior.replace("video browser","camera browser").as_bytes()).is_none());
        // A custom skin may explicitly keep a separate player entry.
        stock.phone[2]=chrome::LAUNCH.iter().position(|e|e.key()=="video").unwrap();
        let old=decode_home(&stock,prior.as_bytes()).unwrap();
        assert_eq!(chrome::LAUNCH[old[0]].key(),"video");
        assert_eq!(AppKind::from_key("видео"),Some(AppKind::Video));
        for name in ["media","медиа","photos","images","фото"] {
            assert_eq!(AppKind::from_key(name),Some(AppKind::Photos));
        }
    }

    #[cfg(feature = "system")]
    #[test]
    fn stock_camera_row_preserves_customized_positions_and_rejects_missing_items() {
        let d = Desktop::new(crate::system::DemoSystem::boxed());
        let old = b"orbita-home-v1 8\nbrowser photos video editor calculator downloads monitor packages phone files settings about \nphone photos video editor calculator downloads monitor packages browser files settings about\n";
        let mut expected = defaults(&d.skin);
        expected.swap(0, d.skin.phone.len());
        assert_eq!(decode_home(&d.skin, old), Some(expected));
        assert!(decode_home(&d.skin, &old[..old.len()-7]).is_none());
        assert!(decode_home(&d.skin, &[old.as_slice(), b"camera"].concat()).is_none());
    }

    #[cfg(feature = "system")]
    #[test]
    fn previous_dock_keeps_user_permutation_on_phone_upgrade() {
        let d=Desktop::new(crate::system::DemoSystem::boxed());
        let legacy = b"orbita-home-v1 8\nbrowser photos video editor calculator downloads monitor terminal files packages settings about \nfiles photos video editor calculator downloads monitor terminal browser packages settings about\n";
        let mut expected=defaults(&d.skin);
        expected.swap(0, d.skin.phone.len() + 1);
        assert_eq!(decode_home(&d.skin,legacy),Some(expected));
        assert!(decode_home(&d.skin,&[legacy.as_slice(),b"phone"].concat()).is_none());
        let corrupt=core::str::from_utf8(legacy).unwrap().replace("files photos","about photos");
        assert!(decode_home(&d.skin,corrupt.as_bytes()).is_none());
    }

    #[test]
    fn slow_presentation_cannot_turn_a_released_icon_tap_into_editing() {
        let mut d = Desktop::new(crate::system::DemoSystem::boxed());
        d.enable_phone();
        input(&mut d,(74.,337.),false,0.1);
        input(&mut d,(74.,337.),true,0.1);
        // A blocking first render can delay the next report beyond the long
        // press threshold. Do not infer a held key from a release report.
        input(&mut d,(74.,337.),false,0.72);
        assert!(!d.phone.as_ref().unwrap().editing);
        assert!(d.windows.iter().any(|w|w.app.kind()==AppKind::Browser));
    }

    #[cfg(feature = "system")]
    #[test]
    fn hold_swap_home_and_dock_persist_reset_and_reject_stale_layout() {
        let mut d = Desktop::new(Box::new(crate::system::ShellPort::demo("Orbita", "CPU")));
        d.settings.look.animations = false;
        d.enable_phone();
        let original = defaults(&d.skin);
        let order = |d: &Desktop| d.phone.as_ref().unwrap().order.clone();
        input(&mut d, (110., 355.), false, 0.5);
        input(&mut d, (110., 355.), true, 0.1);
        input(&mut d, (110., 355.), true, 0.5);
        assert!(d.phone.as_ref().unwrap().editing);
        input(&mut d, (99., 940.), true, 0.11);
        input(&mut d, (99., 940.), false, 0.1);
        assert!(d.windows.is_empty());
        let mut swapped = original.clone();
        swapped.swap(0, d.skin.phone.len());
        assert_eq!(order(&d), swapped);
        let bytes = d.sys.read_file(HOME_FILE).unwrap();
        assert_eq!(decode_home(&d.skin, &bytes), Some(swapped.clone()));
        assert!(decode_home(&d.skin, &[bytes.as_slice(), b"files"].concat()).is_none());
        d.skin.phone.swap(0, 1);
        assert!(decode_home(&d.skin, &bytes).is_none());
        d.skin.phone.swap(0, 1);
        d.enable_phone();
        assert_eq!(order(&d), swapped);
        input(&mut d, (110., 355.), true, 0.15);
        // Observe a stationary contact through the threshold. A delayed
        // release on its own is deliberately a tap on a slow renderer.
        input(&mut d, (110., 355.), true, 0.5);
        assert!(d.phone.as_ref().unwrap().editing);
        input(&mut d, (110., 355.), false, 0.06);
        assert!(d.phone.as_ref().unwrap().editing);
        tap(&mut d, 228., 824.);
        assert_eq!(order(&d), original);
        tap(&mut d, 376., 824.);
        assert!(!d.phone.as_ref().unwrap().editing);
        tap(&mut d, 110., 355.);
        assert_eq!(d.windows.last().unwrap().app.kind(), AppKind::Browser);
    }

    #[test]
    fn a_touch_marker_is_temporary_and_reduced_motion_releases_immediately() {
        let mut d = Desktop::new(DemoSystem::boxed());
        d.enable_phone();
        let pos = (218., 662.);
        input(&mut d, pos, false, 0.5);
        let idle = d.ui.p.frame().instances.len();
        input(&mut d, pos, true, 0.12);
        assert!(d.ui.p.frame().instances.len() > idle);
        input(&mut d, pos, false, 0.12);
        assert!(d.ui.p.frame().instances.len() > idle);
        input(&mut d, pos, false, 0.5);
        assert_eq!(d.ui.p.frame().instances.len(), idle);
        d.settings.look.animations = false;
        input(&mut d, pos, true, 0.05);
        input(&mut d, pos, false, 0.05);
        assert_eq!(d.ui.p.frame().instances.len(), idle);
    }

    #[test]
    fn a_quick_drag_neither_opens_nor_moves_the_icon() {
        let mut d = Desktop::new(DemoSystem::boxed());
        d.enable_phone();
        input(&mut d, (110., 355.), false, 0.4);
        input(&mut d, (110., 355.), true, 0.1);
        input(&mut d, (136., 359.), true, 0.1);
        input(&mut d, (110., 355.), false, 0.1);
        assert!(!d.phone.as_ref().unwrap().editing);
        assert!(d.windows.is_empty());
    }

    #[test]
    fn launcher_uses_selected_visible_entry_on_enter() {
        let mut d = Desktop::new(DemoSystem::boxed());
        let mut input = FrameInput {
            width: 1024,
            height: 620,
            scale: 1.,
            time: 1.,
            ..Default::default()
        };
        d.frame(&input);
        d.toggle_launcher();
        input.time = 1.3;
        d.frame(&input);
        input.time = 1.6;
        for key in [Key::Right, Key::Right, Key::Enter] {
            input.keys.push(KeyEvent {
                key,
                down: true,
                mods: Default::default(),
            });
        }
        d.frame(&input);
        assert!(!d.launcher.open);
        assert_eq!(d.windows.last().unwrap().app.kind(), AppKind::Terminal);
    }
}
