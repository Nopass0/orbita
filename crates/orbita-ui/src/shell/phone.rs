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
    let mut extra = None;
    let header = profile_header(skin);
    let keys = if let Some(keys) = text.strip_prefix(&header) {
        keys
    } else {
        // Migrate only the exact previous layout with one new Phone pin at
        // the beginning of the dock. Validate the old permutation first.
        let &pin = skin.phone_dock.first()?;
        if chrome::LAUNCH[pin].kind != AppKind::Phone { return None; }
        extra = Some(allowed.remove(skin.phone.len()));
        text.strip_prefix(&header.replacen("phone ", "", 1))?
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
    if let Some(pin) = extra { order.insert(skin.phone.len(), pin); }
    Some(order)
}

#[derive(Default)]
pub(super) struct Phone {
    pointer: Option<Vec2>,
    start: Option<(Vec2, f64)>,
    pub(super) panel: pull::Pull,
    recent: bool,
    search: bool,
    query: crate::ui::TextEdit,
    query_scroll: f32,
    control_scroll: f32,
    dismissing: Option<(u64, f32, f64)>,
    order: Vec<usize>,
    editing: bool,
    icon_start: Option<(usize, Vec2, f64)>,
    task_start: Option<(u64, Vec2)>,
    motion: transition::Motion,
    scroll: f32,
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

impl Phone {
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
        let screen = ui.screen();
        if ui.left_pressed() {
            self.start = screen.contains(ui.mouse).then_some((ui.mouse, ui.now));
        }
        if !ui.left_released() {
            return None;
        }
        let (start, time) = self.start.take()?;
        let dy = ui.mouse.y - start.y;
        let dx = (ui.mouse.x - start.x).abs();
        let tap = dx < 12. && dy.abs() < 12.;
        if start.y >= screen.h - BOTTOM {
            if -dy > 54. && -dy > dx {
                return Some(if ui.now - time > 0.65 {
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
pub(super) mod pull;
mod panels;
mod widgets;
mod transition;

impl Desktop {
    /// Use the single-app portrait shell with a touch keyboard and edge gestures.
    /// The host supplies the viewport and maps tablet coordinates into it.
    pub fn enable_phone(&mut self) {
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
            phone.panel.select(page, self.ui.now, self.ui.look.animations);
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
            self.open(AppKind::Phone,None);
            return true;
        }
        if phone.panel.blocks() {
            phone.start = None;
            phone.icon_start = None;
            phone.task_start = None;
            phone.editing = false;
            self.ui.popup = None;
            if !held {
                self.ui.active = None;
            }
        }
        held || phone.panel.blocks()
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
        let time_rect = Rect::new(16., 0., 66., TOP);
        let strip = self.phone_strip();
        let right_rect = strip.frame(top);
        let top_ink = if home {
            chrome::wallpaper_label(&mut self.ui, time_rect, &text::TITLE_MD, time);
            chrome::wallpaper_ink(&self.ui, right_rect).0
        } else {
            self.ui.p.rect(top, 0., Paint::Solid(bar_color));
            self.ui.p.text_in(time_rect, &text::TITLE_MD, time, bar_ink, 0.5);
            if let Some(title) = title {
                let left = top.x + 91.;
                let right = top.right() - strip.right_width();
                let width = self.ui.p.measure(&text::TITLE_SM, title).min((right-left).max(0.));
                let x = (top.center().x-width*0.5).min(right-width).max(left);
                if width > 12. {
                    self.ui.p.text_in(Rect::new(x,top.y,width,top.h), &text::TITLE_SM, title, bar_ink, 0.5);
                }
            }
            bar_ink
        };
        if self.background_call() {
            let pill = Rect::new(8., 10., 76., TOP - 20.);
            self.ui.p.rect(pill, pill.h * 0.5, Paint::Solid(Color::rgb_hex(0x087F45)));
            let (icon,label) = pill.inset_xy(5.,0.).split_left(18.);
            self.ui.icon(Icon::IPhone,icon.center_box(15.,15.),Color::WHITE);
            self.ui.p.text_in(label,&text::TITLE_SM,time,Color::WHITE,0.5);
        }
        strip.draw(self,top,top_ink);
        if !self.background_call() && !self.notices.is_empty() {
            self.ui
                .p
                .rect(Rect::new(77., 21., 7., 7.), 3.5, Paint::Solid(top_ink));
        }
    }

    pub(super) fn draw_phone(&mut self) {
        let mut phone = self.phone.take().unwrap_or_default();
        let screen = self.ui.screen();
        let t = self.ui.theme;
        let language = self.settings.language;
        let gesture = phone.gesture(&self.ui);
        if self.launcher.open {
            self.launcher.open = false;
            self.focused = None;
            phone.recent = false;
            phone.search = true;
            phone.keyboard = true;
            phone.query = Default::default();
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
                    phone.motion.returning(id, self.ui.now);
                } else {
                    phone.motion.cancel();
                }
                phone.keyboard = false;
                self.center_open = false;
                phone.search = false;
                phone.icon_start = None;
                phone.task_start = None;
                phone.recent = gesture == Some(Gesture::Recent) && !self.windows.is_empty();
                self.focused = None;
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
        let cinema = active.is_some_and(|i| match &self.windows[i].app {
            App::Video(_) => true,
            App::Photos(p) => self.ui.views.photos.cinema && !p.in_library(),
            _ => false,
        });
        let dialer = active.is_some_and(|i| matches!(self.windows[i].app, App::Phone(_)));
        if cinema || dialer {
            phone.keyboard = false;
        }
        let bar_color = if cinema { Color::BLACK } else {
            active.and_then(|i| self.windows[i].app.tinted_bg(&self.ui)).unwrap_or(t.surface_base)
        };
        let bar_ink = if cinema { Color::WHITE } else { t.ink };
        let bottom = Rect::new(0., screen.h - BOTTOM, screen.w, BOTTOM);
        let home = active.is_none() && !phone.recent && !phone.search;
        if !home || gesture.is_some() || self.center_open || self.ui.input.pressed(Key::Escape) {
            phone.editing = false;
            phone.icon_start = None;
        }
        self.ui.layer(600, bottom);
        let ink = if home {
            chrome::wallpaper_ink(&self.ui, bottom).0
        } else {
            bar_ink
        };
        if !home {
            self.ui.p.rect(bottom, 0., Paint::Solid(bar_color));
        }
        let gesture_active = phone.start.is_some_and(|(p, _)| p.y >= bottom.y);
        let pull = self.ui.hover_t(id("phone-pull"), gesture_active);
        let style = self.skin.style;
        let width = (bottom.w * style.indicator_width).clamp(88., 166.);
        let bar = bottom
            .center_box(width + pull * 6., style.indicator_height)
            .translate(Vec2::new(0., 11. - 4. * pull));
        self.ui
            .p
            .rect(bar, style.indicator_height * 0.5, Paint::Solid(ink));

        // Keep the home strip quiet. The whole strip still catches upward
        // swipes and a long hold on the handle opens the task switcher.
        if !home && !cinema && !dialer && (active.is_some() || phone.search) {
            let right = Rect::new(screen.w - 78., bottom.y, 74., BOTTOM);
            if phone.keyboard {
                self.ui
                    .icon(Icon::IChevD, right.center_box(23., 23.), t.accent_text);
            } else {
                self.ui
                    .p
                    .text_in(right, &text::LABEL_MD, "ABC", t.accent_text, 0.5);
            }
            if self.ui.interact(id("phone-keys"), right).clicked {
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
            if cinema || home || phone.recent {
                0.
            } else {
                motion::BASE
            },
            Ease::Out,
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
        let label = if !home && !phone.panel.visible() && !chrome::phone_banner_visible(self) {
            let filename;
            let title = if let Some(index) = active {
                if matches!(&self.windows[index].app,App::Photos(p) if !p.in_library()) {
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
        self.phone_status(&time, top, home, bar_ink, bar_color, label.as_deref());
        // A soft-key press is on a different layer from the focused text field.
        // Preserve that field just as a physical keyboard would.
        let keyboard_focus = (self.ui.left_pressed() && self.ui.mouse.y >= area.bottom())
            .then_some(self.ui.focus)
            .flatten();
        self.ui.push_clip(area, 0.);
        self.ui.layer(100, area);
        if let Some(idx) = active {
            let drag = phone
                .start
                .filter(|(start, _)| start.y >= bottom.y)
                .map_or(0., |(start, _)| {
                    ((start.y - self.ui.mouse.y) / (screen.h * 0.36)).clamp(0., 1.)
                });
            let pose = phone
                .motion
                .entering(&mut self.ui, area, self.windows[idx].id, drag);
            let grid = pose.grid_visibility();
            if grid > 0.001 {
                let held = self.ui.hold_input();
                let full = Rect::new(0., TOP, area.w, bottom.y - TOP);
                self.ui.p.push_opacity(grid);
                self.ui
                    .p
                    .push_transform(full.center(), 1. + 0.045 * (1. - grid), Vec2::ZERO);
                self.phone_home(&mut phone, &time, rtc, full);
                self.ui.p.pop_transform();
                self.ui.p.pop_opacity();
                self.ui.resume_input(held);
            }
            self.phone_window(idx, area, pose, true);
        } else if phone.search {
            self.phone_search(&mut phone, area);
        } else if phone.recent {
            self.phone_recents(&mut phone, area);
        } else {
            self.phone_home(&mut phone, &time, rtc, area);
            if self.focused.is_none()
                && let Some((wid, pose)) = phone.motion.leaving(&mut self.ui, area)
                && let Some(idx) = self.windows.iter().position(|w| w.id == wid && !w.closing)
            {
                self.phone_window(idx, area, pose, false);
            }
        }
        self.ui.pop_clip();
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

    fn phone_window(&mut self, idx: usize, mut area: Rect, pose: transition::Pose, front: bool) {
        let held = (!front || pose.scale < 0.80).then(|| self.ui.hold_input());
        let t = self.ui.theme;
        let window = &mut self.windows[idx];
        self.ui.p.push_opacity(pose.opacity);
        self.ui.p.push_transform(area.center(), pose.scale, pose.offset);
        self.ui.p.push_clip(area, pose.corner);
        self.ui.p.rect(
            area,
            0.,
            Paint::Solid(window.app.tinted_bg(&self.ui).unwrap_or(t.surface_base)),
        );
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
        window.app.ui(&mut cx, area);
        cx.ui.p.pop_clip();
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
        let entry = &chrome::LAUNCH[item];
        phone.search = false;
        phone.keyboard = false;
        phone.icon_start = None;
        self.ui.focus = None;
        let current = self
            .windows
            .iter()
            .rev()
            .find(|w| {
                !w.closing
                    && w.app.kind() == entry.kind
                    && entry
                        .arg
                        .is_none_or(|arg| w.app.session_arg().as_deref() == Some(arg))
            })
            .map(|w| w.id);
        if let Some(wid) = current {
            self.set_minimized(wid, false);
            self.ui
                .anims
                .start(win_key(wid, 1), 0., 1., motion::WINDOW, Ease::Out, self.ui.now);
        } else {
            self.open(entry.kind, entry.arg);
        }
        if let Some(id) = self.focused {
            phone.motion.launched(id, from);
        }
    }

    fn phone_search(&mut self, phone: &mut Phone, area: Rect) {
        let lang = self.settings.language;
        let t = self.ui.theme;
        let locale = self.ui.locale.clone();
        let mut style = self.ui.menu_style();
        style.fill = t.surface_base.percent(0.91);
        self.ui.p.glass(area, 0., &style, &[]);
        let search = Rect::new(18., area.y + 10., area.w - 84., 51.);
        let cancel = Rect::new(search.right() + 6., search.y, 54., 51.);
        let sid = id("phone-query");
        self.ui.focus = Some(sid);
        let enter = self.ui.text_field(
            sid,
            search,
            &mut phone.query,
            lang.text("Поиск приложений", "Find apps"),
            Some(Icon::ISearch),
        );
        if enter.pressed {
            phone.keyboard = true;
        }
        if self
            .ui
            .icon_button(id("phone-cancel"), cancel, Icon::IClose, false)
            .clicked
        {
            phone.search = false;
            phone.keyboard = false;
            self.ui.focus = None;
        }
        let query = phone.query.text.to_lowercase();
        let list = Rect::new(
            18.,
            search.bottom() + 16.,
            area.w - 36.,
            (area.h - 88.).max(1.),
        );
        let mut matches = [0usize; chrome::LAUNCH.len()];
        let mut count = 0;
        for &item in &self.skin.launcher {
            let entry = &chrome::LAUNCH[item];
            if query.is_empty()
                || entry.key().contains(&query)
                || entry
                    .localized(lang, &locale)
                    .to_lowercase()
                    .contains(&query)
            {
                matches[count] = item;
                count += 1;
            }
        }
        if !self.ui.input.text.is_empty() || self.ui.input.pressed(Key::Backspace) {
            phone.query_scroll = 0.;
        }
        let offset = self.ui.scroll(
            id("phone-results"),
            list,
            count as f32 * 77.,
            &mut phone.query_scroll,
        );
        self.ui.push_clip(list, 0.);
        let mut launch = None;
        for (i, &item) in matches[..count].iter().enumerate() {
            let entry = &chrome::LAUNCH[item];
            let row = Rect::new(list.x, list.y + i as f32 * 77. - offset, list.w - 8., 72.);
            if row.intersect(&list).is_empty() {
                continue;
            }
            let resp = self.ui.interact(id2(id("phone-result"), item as u64), row);
            if resp.down {
                self.ui.p.rect(row, 15., Paint::Solid(t.accent_soft));
            }
            chrome::launch_icon(self, entry, Rect::new(row.x + 8., row.y + 9., 54., 54.));
            let label = self.ui.p.ellipsize(
                &text::TITLE_MD,
                entry.localized(lang, &locale),
                row.w - 102.,
            );
            self.ui.p.text_in(
                Rect::new(row.x + 82., row.y, row.w - 102., row.h),
                &text::TITLE_MD,
                &label,
                t.ink,
                0.,
            );
            self.ui.p.rect(
                Rect::new(row.x + 80., row.bottom(), row.w - 90., 1.),
                0.,
                Paint::Solid(t.stroke_subtle),
            );
            if resp.clicked {
                launch = Some((item, row.center()));
            }
        }
        if count == 0 {
            self.ui.p.text_in(
                list,
                &text::TITLE_MD,
                lang.text("Ничего не найдено", "No results"),
                t.ink_muted,
                0.5,
            );
        } else if enter.clicked {
            launch = Some((matches[0], search.center()));
        }
        self.ui.pop_clip();
        if let Some((item, from)) = launch {
            self.phone_open(phone, item, from);
        }
    }

    fn phone_home(&mut self, phone: &mut Phone, time: &str, rtc: Option<crate::system::WallClock>, r: Rect) {
        let t = self.ui.theme;
        let lang = self.settings.language;
        let locale = self.ui.locale.clone();
        let skin = self.skin.style;
        let margin = (r.w * 0.037).clamp(10., 30.);
        let columns = skin.phone_columns;
        let rows = self.skin.phone.len().div_ceil(columns) as f32;
        let dock_count = self.skin.phone_dock.len();
        let dock_side = skin
            .phone_icon
            .min((r.w - 3. * margin) / dock_count as f32 - 12.)
            .min(r.h * 0.115)
            .max(18.);
        let dock_h = dock_side + margin * 1.9;
        let dock = Rect::new(margin, r.bottom() - dock_h - 6., r.w - margin * 2., dock_h);
        let mut glass = self.ui.glass_style();
        glass.fill = t.surface_raised.with_alpha(skin.dock_opacity);
        glass.highlight = Color::TRANSPARENT;
        glass.border = Color::TRANSPARENT;
        self.ui
            .p
            .glass(dock, skin.phone_dock_radius.min(dock.h * 0.42), &glass, &[]);
        let search = Rect::new(r.center().x - 61., dock.y - 72., 122., 44.);
        if let Some((_, origin, start)) = phone.icon_start {
            if !phone.editing {
                if origin.sub(self.ui.mouse).length() >= 15. {
                    phone.icon_start = None;
                } else if self.ui.now - start >= HOLD_SECONDS {
                    phone.editing = true;
                } else {
                    self.ui.anims.mark_active();
                }
            }
        }
        let mut save = false;
        if phone.editing {
            use crate::ui::{ButtonKind, ButtonSize};
            let width = 132_f32.min((r.w - 40.) / 2.);
            let reset = Rect::new(r.center().x - 6. - width, search.y, width, search.h);
            let done = Rect::new(r.center().x + 6., search.y, width, search.h);
            let plate = reset.union(&done).inset(-7.);
            self.ui.p.rect_ex(
                plate,
                21_f32.into(),
                Paint::Solid(t.surface_base.with_alpha(0.92)),
                1.,
                t.glass_border,
            );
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
        } else {
            let resp = self.ui.interact(id("phone-find"), search);
            let down = self.ui.hover_t(id("phone-find-tint"), resp.down);
            let pill = search.center_box(104. - down * 4., 35. - down * 2.);
            self.ui.p.rect(
                pill,
                pill.h / 2.,
                Paint::Solid(t.surface_raised.with_alpha(0.58 + 0.25 * down)),
            );
            self.ui.icon(
                Icon::ISearch,
                Rect::new(pill.x + 17., pill.center().y - 8., 16., 16.),
                t.ink,
            );
            self.ui.p.text_in(
                Rect::new(pill.x + 39., pill.y, pill.w - 41., pill.h),
                &text::LABEL_MD,
                lang.text("Поиск", "Search"),
                t.ink,
                0.,
            );
            if resp.clicked {
                phone.search = true;
                phone.keyboard = true;
                phone.query = Default::default();
                phone.query_scroll = 0.;
            }
        }
        // Leave enough usable icon rows even in a small viewport or a
        // custom layout with fewer columns. Hidden widgets release their area.
        let available = (search.y - r.y - 14.).max(0.);
        let head = (r.h * skin.widget_height)
            .min(available * 0.42)
            .min((available - rows * 68.).max(0.));
        self.phone_widgets(phone, Rect::new(r.x, r.y, r.w, head), time, rtc);
        let cw = (r.w - 2. * margin) / columns as f32;
        let ch = ((search.y - r.y - head - 14.) / rows).clamp(24., (r.h * skin.phone_row_height).max(24.));
        let side = skin.phone_icon.min(cw - 15.).min(ch - 40.).max(22.);
        let mut launch = None;
        let dock_cw = (dock.w - margin) / dock_count as f32;
        let mut held = None;
        let mut drop_target = None;
        for idx in 0..phone.order.len() {
            let pinned = idx >= self.skin.phone.len();
            let item = phone.order[idx];
            let (cell, base) = if pinned {
                let i = idx - self.skin.phone.len();
                (
                    Rect::new(
                        dock.x + margin * 0.5 + dock_cw * i as f32,
                        dock.y,
                        dock_cw,
                        dock.h,
                    ),
                    dock_side,
                )
            } else {
                (
                    Rect::new(
                        margin + cw * (idx % columns) as f32,
                        r.y + head + ch * (idx / columns) as f32,
                        cw,
                        ch,
                    ),
                    side,
                )
            };
            let entry = &chrome::LAUNCH[item];
            let key = id2(id("phone-icon"), item as u64);
            let resp = self.ui.interact(key, cell);
            if resp.pressed {
                phone.icon_start = Some((idx, self.ui.mouse, self.ui.now));
                self.ui.anims.mark_active();
            }
            let grabbed = phone.editing && phone.icon_start.is_some_and(|(key, _, _)| key == idx);
            if phone.editing && phone.icon_start.is_some() && cell.contains(self.ui.mouse) {
                drop_target = Some(idx);
                self.ui.p.rect_ex(
                    cell.inset(3.),
                    22_f32.into(),
                    Paint::Solid(t.accent_soft),
                    2.,
                    t.accent,
                );
            }
            let k = self.ui.hover_t(key, resp.down);
            let size = base * (1. - 0.09 * k);
            let offset = if pinned || ch < 64. { 0. } else { 15. };
            let icon = cell.center_box(size, size).translate(Vec2::new(0., -offset));
            if grabbed {
                held = Some((idx, item, base));
                self.ui.p.push_opacity(0.28);
            }
            chrome::launch_icon(self, entry, icon);
            if grabbed {
                self.ui.p.pop_opacity();
            }
            if offset > 0. {
                let name = entry.localized(lang, &locale);
                let mut label = tokens::TextStyle {
                    size: skin.phone_label_size,
                    line: 22.,
                    tracking: -0.2,
                    ..text::LABEL_MD
                };
                let full_width = self.ui.p.measure(&label, name);
                let room = (cell.w - 4.).max(12.);
                if full_width > room {
                    label.size = (label.size * room / full_width).max(11.);
                }
                let title = self.ui.p.ellipsize(&label, name, room);
                chrome::wallpaper_label(
                    &mut self.ui,
                    Rect::new(cell.x, icon.bottom() + 5., cell.w, 23.),
                    &label,
                    &title,
                );
            }
            if !phone.editing
                && resp.clicked
                && phone
                    .icon_start
                    .is_some_and(|(key, pos, _)| key == idx && pos.sub(self.ui.mouse).length() < 15.)
            {
                launch = Some((item, icon.center()));
            }
        }
        if let Some((idx, item, side)) = held {
            if self.ui.left_released() {
                if let Some(other) = drop_target.filter(|&other| other != idx) {
                    phone.order.swap(idx, other);
                    save = true;
                }
            } else {
                let size = side * 1.12;
                let at = self.ui.mouse;
                let icon = Rect::new(at.x - size / 2., at.y - size * 0.75, size, size);
                chrome::launch_icon(self, &chrome::LAUNCH[item], icon);
            }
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
        if let Some((item, from)) = launch {
            self.phone_open(phone, item, from);
        }
    }

    fn phone_recents(&mut self, phone: &mut Phone, r: Rect) {
        let t = self.ui.theme;
        let lang = self.settings.language;
        let panel = r.inset(20.);
        let mut style = self.ui.menu_style();
        style.fill = t.surface_base.with_alpha(0.9);
        self.ui.p.glass(panel, 30., &style, &[]);
        self.ui.p.text_in(
            Rect::new(panel.x + 24., panel.y + 12., panel.w - 48., 50.),
            &text::TITLE_LG,
            lang.text("Открытые приложения", "Open apps"),
            t.ink,
            0.,
        );
        let list = Rect::new(panel.x + 10., panel.y + 72., panel.w - 20., panel.h - 88.);
        let scroll = self.ui.scroll(
            id("phone-recents"),
            list,
            self.windows.len() as f32 * 86.,
            &mut phone.scroll,
        );
        self.ui.push_clip(list, 0.);
        let mut action = None;
        for (i, w) in self.windows.iter().rev().filter(|w| !w.closing).enumerate() {
            let mut row = Rect::new(list.x, list.y + 86. * i as f32 - scroll, list.w - 10., 80.);
            if row.intersect(&list).is_empty() {
                continue;
            }
            let key = id2(id("phone-task"), w.id);
            let (open, close) = row.split_left(row.w - 68.);
            let tap = self.ui.interact(key, open);
            if tap.pressed {
                phone.task_start = Some((w.id, self.ui.mouse));
            }
            let mut offset = 0.;
            if let Some((wid, from)) = phone.task_start.filter(|(wid, _)| *wid == w.id) {
                let delta = self.ui.mouse.sub(from);
                if delta.x.abs() > 12. && delta.x.abs() > delta.y.abs() && !self.ui.panning() {
                    offset = delta.x;
                    if self.ui.left_released() && offset.abs() > row.w * 0.27 {
                        action = Some((wid, true));
                    }
                } else if tap.clicked && delta.length() <= 12. {
                    action = Some((wid, false));
                }
            }
            if self.ui.interact(id2(key, 1), close).clicked {
                action = Some((w.id, true));
            }
            if offset.abs() > 28. {
                self.ui.p.rect(
                    row,
                    18.,
                    Paint::Solid(t.danger.percent((offset.abs() / row.w).min(0.82))),
                );
                let x = if offset < 0. {
                    row.right() - 52.
                } else {
                    row.x + 24.
                };
                self.ui.icon(
                    Icon::ITrash,
                    Rect::new(x, row.center().y - 12., 24., 24.),
                    t.ink,
                );
            }
            row.x += offset;
            let (open, close) = row.split_left(row.w - 68.);
            self.ui.p.rect(
                row,
                18.,
                Paint::Solid(if tap.down {
                    t.surface_overlay
                } else {
                    t.surface_raised
                }),
            );
            let kind = w.app.kind();
            crate::apps::draw_app_icon(
                &mut self.ui,
                kind,
                Rect::new(row.x + 14., row.y + 15., 50., 50.),
                false,
            );
            self.ui.p.text_in(
                Rect::new(row.x + 82., row.y, open.w - 90., 80.),
                &text::TITLE_MD,
                self.ui.locale.app(kind, lang),
                t.ink,
                0.,
            );
            self.ui
                .icon(Icon::IClose, close.center_box(20., 20.), t.ink_muted);
        }
        if self.ui.left_released() {
            phone.task_start = None;
        }
        self.ui.pop_clip();
        if let Some((id, close)) = action {
            if close {
                self.close(id);
            } else {
                self.set_minimized(id, false);
                phone.motion.launched(id, self.ui.mouse);
                self.ui.anims.start(win_key(id, 1), 0., 1., motion::WINDOW, Ease::Out, self.ui.now);
            }
        }
        if self.windows.iter().all(|w| w.closing) {
            phone.recent = false;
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
    fn search_on_screen_keyboard_and_swipe_to_dismiss() {
        let mut d = Desktop::new(DemoSystem::boxed());
        d.enable_phone();
        d.settings.look.animations = false;
        tap(&mut d, 300., 786.);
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
        assert!(d.windows.iter().all(|w| w.id != wid || w.closing));
    }

    #[cfg(feature = "system")]
    #[test]
    fn previous_dock_keeps_user_permutation_on_phone_upgrade() {
        let d=Desktop::new(crate::system::DemoSystem::boxed());
        let legacy = b"orbita-home-v1 8\nbrowser photos video editor calculator downloads monitor terminal files packages settings about \nfiles photos video editor calculator downloads monitor terminal browser packages settings about\n";
        let mut expected=defaults(&d.skin);
        expected.swap(0,9);
        assert_eq!(decode_home(&d.skin,legacy),Some(expected));
        assert!(decode_home(&d.skin,&[legacy.as_slice(),b"phone"].concat()).is_none());
        let corrupt=core::str::from_utf8(legacy).unwrap().replace("files photos","about photos");
        assert!(decode_home(&d.skin,corrupt.as_bytes()).is_none());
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
        input(&mut d, (99., 877.), true, 0.11);
        input(&mut d, (99., 877.), false, 0.1);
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
        input(&mut d, (110., 355.), false, 0.5);
        assert!(d.phone.as_ref().unwrap().editing);
        tap(&mut d, 228., 782.);
        assert_eq!(order(&d), original);
        tap(&mut d, 376., 782.);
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
