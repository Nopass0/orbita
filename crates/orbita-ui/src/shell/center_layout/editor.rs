//! Single modal editor. All interaction happens on a draft, with an explicit
//! confirmation after which the updated layout is applied to the current skin.
use super::*;
use crate::ui::{ButtonKind, ButtonSize};

pub(in crate::shell) struct Editor {
    draft: Layout,
    groups: Vec<usize>,
    tab: usize,
    selected: usize,
    keyboard: bool,
    scroll: f32,
    grab: Option<Grab>,
    error: Option<String>,
    start: f64,
    close: Option<f64>,
    last: f64,
}
#[derive(Clone, Copy)]
struct Grab {
    id: usize,
    dx: f32,
    dy: f32,
}

fn columns(width: f32) -> usize {
    if width >= 378. { 3 } else { 2 }
}

fn name(key: &str, l: Language) -> (Icon, &'static str, u32) {
    match key {
        "network" => (Icon::IGlobe, l.text("Сеть", "Network"), 0x147cf7),
        "sound" => (Icon::IVolume, l.text("Звук", "Sound"), 0xec4275),
        "theme" => (Icon::IContrast, l.text("Тема", "Theme"), 0x516bf2),
        "quiet" => (
            Icon::IFocus,
            l.text("Не беспокоить", "Do Not Disturb"),
            0x875bea,
        ),
        "night-light" => (Icon::IMoon, l.text("Ночной свет", "Night Light"), 0xef8827),
        "animations" => (Icon::IMotion, l.text("Анимации", "Motion"), 0x04968a),
        "display" => (Icon::IDisplay, l.text("Экран", "Display"), 0x0b93da),
        "mute" => (Icon::IMute, l.text("Без звука", "Mute"), 0xf05c4f),
        "rotation-lock" => (
            Icon::IRotate,
            l.text("Ориентация", "Rotation lock"),
            0xe55367,
        ),
        "camera" => (Icon::ICamera, l.text("Камера", "Camera"), 0x547ac5),
        "airplane" => (Icon::IPlane, l.text("Авиарежим", "Airplane Mode"), 0xee8827),
        "brightness" => (Icon::ISun, l.text("Яркость", "Brightness"), 0xed9d1c),
        "volume" => (Icon::IVolume, l.text("Громкость", "Volume"), 0x5581e2),
        "notifications" => (
            Icon::IBell,
            l.text("Уведомления", "Notifications"),
            0xe5415a,
        ),
        "clock" => (
            Icon::IClock,
            l.text("Дата и время", "Date and Time"),
            0x528ee7,
        ),
        "recent" => (
            Icon::IRestore,
            l.text("Обзор окон", "App Switcher"),
            0x6d71e7,
        ),
        "lock" => (Icon::ILock, l.text("Заблокировать", "Lock"), 0x6d61ce),
        "search" => (Icon::ISearch, l.text("Поиск", "Search"), 0x1687eb),
        "preview" => (
            Icon::IEye,
            l.text("Текст уведомлений", "Message previews"),
            0x217dec,
        ),
        "time" => (Icon::IClock, l.text("Время", "Time"), 0x27a291),
        "badges" => (Icon::IGrid, l.text("Значки", "Icons"), 0x7975e2),
        _ => (
            Icon::IList,
            l.text("Компактный вид", "Compact rows"),
            0xeb5774,
        ),
    }
}

fn section_title(group: usize, l: Language) -> &'static str {
    match group {
        CONTROLS | QUICK => l.text("Плитки", "Tiles"),
        BUTTONS => l.text("Кнопки", "Buttons"),
        LEVELS => l.text("Шкалы", "Levels"),
        _ => l.text("События", "Alerts"),
    }
}

fn label(ui: &mut Ui, r: Rect, style: &tokens::TextStyle, title: &str, ink: Color, align: f32) {
    let value = ui.p.ellipsize(style, title, r.w.max(1.));
    ui.p.text_in(r, style, &value, ink, align);
}

impl Editor {
    pub(in crate::shell) fn suspend_grab(&mut self) {
        self.grab = None;
    }

    pub(super) fn new(draft: Layout, groups: Vec<usize>, notices: bool, now: f64) -> Self {
        let tab = groups
            .iter()
            .position(|&g| (g == NOTICES) == notices)
            .unwrap_or(0);
        Self {
            draft,
            groups,
            tab,
            selected: 0,
            keyboard: false,
            scroll: 0.,
            grab: None,
            error: None,
            start: now,
            close: None,
            last: now,
        }
    }

    fn select_tab(&mut self) {
        self.selected = 0;
        self.scroll = 0.;
        self.error = None;
        self.grab = None;
    }

    fn toggle(&mut self, i: usize, l: Language) {
        let group = self.groups[self.tab];
        self.error = if self.draft.toggle(group, i) {
            None
        } else if group == BUTTONS {
            Some(
                l.text(
                    "Сначала освободите одну из четырёх кнопок",
                    "Remove one of the four buttons first",
                )
                .into(),
            )
        } else {
            Some(
                l.text(
                    "Оставьте один доступный элемент",
                    "Keep at least one available control",
                )
                .into(),
            )
        };
    }

    fn keys(&mut self, ui: &mut Ui, viewport: Rect, step: f32, cols: usize, l: Language) {
        let input = &ui.input;
        if self.grab.is_some() {
            return;
        }
        if input.pressed(Key::Left) || input.pressed(Key::Right) {
            let direction = if input.pressed(Key::Left) {
                self.groups.len() - 1
            } else {
                1
            };
            self.tab = (self.tab + direction) % self.groups.len();
            self.select_tab();
            self.keyboard = true;
        }
        let group = self.groups[self.tab];
        let rows = &mut self.draft.0[group];
        if input.pressed(Key::Up) || input.pressed(Key::Down) {
            let next = if input.pressed(Key::Down) {
                (self.selected + 1).min(rows.len() - 1)
            } else {
                self.selected.saturating_sub(1)
            };
            if group != NOTICES && (input.mods.ctrl || input.mods.shift) {
                rows.swap(next, self.selected);
            }
            self.selected = next;
            self.keyboard = true;
            let y = (next / cols) as f32 * step;
            self.scroll = self.scroll.min(y).max(y + step - viewport.h);
        }
        if input.pressed(Key::Space) {
            self.toggle(self.selected, l);
            self.keyboard = true;
        }
        if ui.left_pressed() {
            self.keyboard = false;
        }
    }

    fn rows(&mut self, d: &mut Desktop, viewport: Rect) {
        let l = d.settings.language;
        let style = d.skin.style;
        let ui = &mut d.ui;
        let t = ui.theme;
        let grid = d.phone.is_some() && viewport.w >= 222.;
        let cols = if grid { columns(viewport.w) } else { 1 };
        let pitch = viewport.w / cols as f32;
        let step = if grid {
            style.center_edit_height * 2.
        } else {
            style.center_edit_height
        };
        self.keys(ui, viewport, step, cols, l);
        let group = self.groups[self.tab];
        let list_key = id2(id("center-draft-list"), group as u64);
        let length = self.draft.0[group].len();
        let total = step * length.div_ceil(cols) as f32;
        let grips = group != NOTICES;
        let scroll_area = if grips && ui.touch && !grid {
            viewport.split_right(54.).0
        } else {
            viewport
        };
        let dy = (ui.now - self.last).clamp(0., 0.05) as f32;
        self.last = ui.now;
        let scroll = if let Some(grab) = self.grab {
            let drift = if ui.mouse.y < viewport.y + 33. {
                (ui.mouse.y - viewport.y - 33.).max(-42.)
            } else {
                (ui.mouse.y - viewport.bottom() + 33.).clamp(0., 42.)
            };
            self.scroll = (self.scroll + drift * dy * 9.).clamp(0., (total - viewport.h).max(0.));
            let y = ui.mouse.y - grab.dy - viewport.y + self.scroll;
            let x = ui.mouse.x - grab.dx - viewport.x;
            let col = (math::floor(x / pitch).max(0.) as usize).min(cols - 1);
            let row = (math::floor(y / step).max(0.) as usize).min(length.div_ceil(cols) - 1);
            let dest = (row * cols + col).min(length - 1);
            let rows = &mut self.draft.0[group];
            if let Some(i) = rows.iter().position(|r| r.id == grab.id)
                && dest != i
            {
                let moved = rows.remove(i);
                rows.insert(dest, moved);
                self.selected = dest;
            }
            ui.anims.mark_active();
            ui.anim(id2(list_key, 0x5c), self.scroll, 0., Ease::Out)
        } else {
            ui.scroll(list_key, scroll_area, total, &mut self.scroll)
        };
        ui.push_clip(viewport, 0.);
        let mut toggle = None;
        let rows = &self.draft.0[group];
        let track = self.grab.map(|g| g.id);
        for (i, item) in rows
            .iter()
            .enumerate()
            .filter(|(_, r)| Some(r.id) != track)
            .chain(rows.iter().enumerate().filter(|(_, r)| Some(r.id) == track))
        {
            let key = id2(list_key, 0x400 + item.id as u64);
            let held = self.grab.filter(|g| g.id == item.id);
            let y = if let Some(grab) = held {
                let pos = ui.mouse.y - grab.dy;
                let pos = pos.clamp(
                    viewport.y + step / 2.,
                    (viewport.bottom() - step / 2.).max(viewport.y + step / 2.),
                );
                ui.anim(
                    id2(key, 2),
                    pos - viewport.y + scroll - step / 2.,
                    0.,
                    Ease::Out,
                )
            } else {
                ui.anim(
                    id2(key, 2),
                    step * (i / cols) as f32,
                    motion::FAST,
                    Ease::Out,
                )
            };
            if grid {
                let x = if let Some(grab) = held {
                    let pos = (ui.mouse.x - grab.dx - viewport.x - pitch / 2.)
                        .clamp(0., viewport.w - pitch);
                    ui.anim(id2(key, 8), pos, 0., Ease::Out)
                } else {
                    ui.anim(
                        id2(key, 8),
                        pitch * (i % cols) as f32,
                        motion::FAST,
                        Ease::Out,
                    )
                };
                let slot =
                    Rect::new(viewport.x + x, viewport.y + y - scroll, pitch, step).inset(4.);
                if slot.intersect(&viewport).is_empty() {
                    continue;
                }
                let (icon, title, color) = name(registry(group)[item.id], l);
                let (handle, _) = slot.split_top(46.);
                let (_, grip) = handle.split_right(47.);
                if grips {
                    let drag = ui.interact(id2(key, 3), grip);
                    if drag.pressed {
                        self.grab = Some(Grab {
                            id: item.id,
                            dx: ui.mouse.x - slot.center().x,
                            dy: ui.mouse.y - slot.center().y,
                        });
                        self.selected = i;
                    }
                }
                let touch = ui.interact(key, slot);
                if touch.clicked && !ui.panning() && track.is_none() {
                    toggle = Some(i);
                }
                let k = ui.anim(
                    id2(key, 5),
                    if item.enabled { 1. } else { 0. },
                    motion::FAST,
                    Ease::Soft,
                );
                let lift = ui.hover_t(key, held.is_some());
                let press = ui.hover_t(id2(key, 4), touch.down);
                let radius = style.center_edit_radius.min(slot.h * 0.35);
                let tint = Color::rgb_hex(color);
                ui.p.push_transform(slot.center(), 1. - 0.051 * press + 0.052 * lift, Vec2::ZERO);
                if lift > 0.001 {
                    ui.p.shadow(
                        slot,
                        radius,
                        Shadow::new(0., 6., 18., 0., t.shadow.fade(0.3 * lift)),
                    );
                }
                ui.lens(
                    slot,
                    radius,
                    t.surface_overlay
                        .mix(tint, k * 0.105)
                        .mix(t.accent_soft, lift * 0.62)
                        .with_alpha(style.center_edit_opacity),
                );
                let diameter = (slot.h * 0.41).clamp(31., 48.).min(slot.w * 0.4);
                let badge = slot
                    .center_box(diameter, diameter)
                    .translate(Vec2::new(0., -slot.h * 0.065));
                ui.p.rect(
                    badge,
                    diameter / 2.,
                    Paint::Solid(t.surface_base.mix(tint, k)),
                );
                ui.icon_w(
                    icon,
                    badge.inset(diameter * 0.22),
                    t.ink_muted.mix(Color::WHITE, k),
                    1.2,
                );
                let sign = Rect::new(slot.x + 8., slot.y + 8., 22., 22.);
                let color = if grips {
                    Color::rgb_hex(0x25a773).mix(t.danger, k)
                } else {
                    t.ink_faint.mix(t.accent, k)
                };
                ui.p.rect(sign, 11., Paint::Solid(color));
                let mark = if !item.enabled {
                    Icon::IPlus
                } else if grips {
                    Icon::IMinus
                } else {
                    Icon::ICheck
                };
                ui.icon_w(mark, sign.inset(3.), Color::WHITE, 1.35);
                if grips {
                    for oy in [0., 4., 8.] {
                        ui.p.rect(
                            Rect::new(slot.right() - 28., slot.y + 14. + oy, 17., 1.7),
                            0.85,
                            Paint::Solid(t.ink_muted.fade(0.75)),
                        );
                    }
                }
                let text_box = Rect::new(slot.x + 5., slot.bottom() - 30., slot.w - 10., 23.);
                let title = if group == CONTROLS && item.id == 3 {
                    l.text("Фокус", "Focus")
                } else {
                    title
                };
                let font = if ui.p.measure(&text::BODY_MD, title) > text_box.w {
                    text::LABEL_SM
                } else {
                    text::BODY_MD
                };
                label(ui, text_box, &font, title, t.ink_muted.mix(t.ink, k), 0.5);
                if self.keyboard && self.selected == i {
                    ui.p.rect_ex(
                        slot,
                        crate::geom::Radii::all(radius),
                        Paint::Solid(Color::TRANSPARENT),
                        2.,
                        t.accent,
                    );
                }
                ui.p.pop_transform();
                continue;
            }
            let slot = Rect::new(
                viewport.x + 1.,
                viewport.y + y - scroll + 2.,
                viewport.w
                    - 2.
                    - if ui.touch || total <= viewport.h {
                        0.
                    } else {
                        10.
                    },
                step - 5.,
            );
            if slot.intersect(&viewport).is_empty() {
                continue;
            }
            let (main, handle) = slot.split_right(if grips { 52. } else { 64. });
            let hit = ui.interact(key, main);
            if hit.clicked && !ui.panning() {
                toggle = Some(i);
            }
            let lifted = ui.hover_t(
                key,
                hit.down || held.is_some() || (!ui.touch && hit.hovered),
            );
            let bg = t.surface_overlay.mix(t.accent_soft, lifted * 0.85);
            let radius = style.center_edit_radius.min(slot.h / 2.);
            if held.is_some() {
                ui.p.shadow(
                    slot,
                    radius,
                    Shadow::new(0., 5., 16., 0., t.shadow.fade(0.28)),
                );
            }
            ui.lens(
                slot,
                radius,
                bg.with_alpha(if held.is_some() {
                    1.
                } else {
                    style.center_edit_opacity
                }),
            );
            let on = ui.anim(
                id2(key, 5),
                if item.enabled { 1. } else { 0. },
                motion::FAST,
                Ease::Out,
            );
            let (icon, title, accent) = name(registry(group)[item.id], l);
            let tint = Color::rgb_hex(accent);
            let mid = slot.center().y;
            let badge = Rect::new(slot.x + 11., mid - 16., 32., 32.);
            ui.p.rect(badge, 16., Paint::Solid(t.ink_faint.mix(tint, on)));
            ui.icon_w(icon, badge.inset(6.), Color::WHITE, 1.13);
            let text_box = Rect::new(
                badge.right() + 11.,
                slot.y,
                main.right() - badge.right() - if grips { 41. } else { 12. },
                slot.h,
            );
            let ink = t.ink_muted.mix(t.ink, on);
            label(ui, text_box, &text::TITLE_SM, title, ink, 0.);
            if grips {
                let round = Rect::new(main.right() - 26., mid - 12., 24., 24.);
                let accent = Color::rgb_hex(0x24ac6a).mix(t.danger, on);
                ui.p.rect(round, 12., Paint::Solid(accent));
                ui.icon_w(
                    if item.enabled {
                        Icon::IMinus
                    } else {
                        Icon::IPlus
                    },
                    round.inset(4.),
                    Color::WHITE,
                    1.25,
                );
                let resp = ui.interact(id2(key, 3), handle);
                if resp.pressed {
                    self.grab = Some(Grab {
                        id: item.id,
                        dx: 0.,
                        dy: ui.mouse.y - mid,
                    });
                    self.selected = i;
                }
                if resp.hovered || resp.down {
                    ui.cursor = CursorKind::Hand;
                }
                for offset in [-4., 0., 4.] {
                    ui.p.rect(
                        Rect::new(handle.center().x - 8., mid + offset - 1., 16., 2.),
                        1.,
                        Paint::Solid(t.ink_muted),
                    );
                }
            } else {
                let mut state = item.enabled;
                if ui
                    .toggle(id2(key, 4), handle.center_box(43., 25.), &mut state)
                    .clicked
                {
                    toggle = Some(i);
                }
            }
            if self.keyboard && i == self.selected {
                ui.p.rect_ex(
                    slot,
                    crate::geom::Radii::all(radius),
                    Paint::Solid(Color::TRANSPARENT),
                    2.,
                    t.accent,
                );
            }
        }
        ui.pop_clip();
        if let Some(i) = toggle {
            self.toggle(i, l)
        }
        if ui.left_released() || !ui.input.buttons.has(crate::input::MouseButtons::LEFT) {
            self.grab = None;
        }
    }
}

fn action(ui: &mut Ui, key: u64, r: Rect, icon: Icon, primary: bool) -> bool {
    let hit = ui.interact(key, r);
    let t = ui.theme;
    let k = ui.hover_t(key, hit.down);
    let bounds = r.inset(2. + k * 3.);
    let bg = if primary { t.accent } else { t.surface_overlay };
    ui.lens(
        bounds,
        bounds.h * 0.5,
        bg.mix(t.ink, k * 0.08).with_alpha(0.94),
    );
    ui.icon_w(
        icon,
        r.center_box(21., 21.),
        if primary { t.on_accent } else { t.ink },
        1.25,
    );
    hit.clicked
}

impl Desktop {
    pub(in crate::shell) fn draw_center_editor(&mut self) {
        let Some(mut edit) = self.center_layout.editor.take() else {
            return;
        };
        let style = self.skin.style;
        let screen = self.ui.primary_screen();
        let l = self.settings.language;
        let t = self.ui.theme;
        let phone = self.phone.is_some();
        let duration = if self.ui.look.animations {
            style.customize_duration as f64
        } else {
            0.
        };
        let now = self.ui.now;
        let level = if let Some(start) = edit.close {
            if duration <= 0. || now - start >= duration * 0.68 {
                return;
            }
            1. - Ease::Soft.apply(((now - start) / (duration * 0.68)).clamp(0., 1.) as f32)
        } else if duration > 0. {
            Ease::Out.apply(((now - edit.start) / duration).clamp(0., 1.) as f32)
        } else {
            1.
        };
        let ui = &mut self.ui;
        ui.layer(65_000, screen);
        if level < 1. {
            ui.anims.mark_active();
        }
        let held = edit.close.is_some().then(|| ui.hold_input());
        let w = (screen.w - 20.).min(if phone {
            540.
        } else {
            style.center_width + 12.
        });
        let max_rows = edit
            .groups
            .iter()
            .map(|&g| edit.draft.0[g].len())
            .max()
            .unwrap_or(1);
        let max_h = (screen.h - if phone { phone::TOP + 42. } else { 84. }).max(170.);
        let inner_w = w - if w >= 360. { 34. } else { 24. };
        let lines = if phone && inner_w >= 222. {
            max_rows.div_ceil(columns(inner_w)) * 2
        } else {
            max_rows
        };
        let h = (style.center_edit_height * lines as f32 + 228.).min(max_h);
        let x = if phone {
            screen.center().x - w / 2.
        } else {
            screen.right() - w - 12.
        };
        let y = if phone {
            screen.y + (screen.h - h) * 0.5 + 9.
        } else if self.settings.bottom {
            screen.bottom() - h - 52.
        } else {
            screen.y + 52.
        };
        let r = Rect::new(x, y, w, h);
        let slide = if phone {
            (1. - level) * 72.
        } else {
            (1. - level) * -16.
        };
        ui.p.push_opacity(level);
        ui.p.rect(
            screen,
            0.,
            Paint::Solid(Color::BLACK.fade(if phone { 0.39 } else { 0.23 })),
        );
        ui.p.push_transform(r.center(), 0.96 + 0.04 * level, Vec2::new(0., slide));
        let mut material = ui.menu_style();
        material.fill = t.surface_base.with_alpha(style.center_edit_opacity);
        let shadows = ui.menu_shadow();
        let radius = (style.center_edit_radius + 12.).min(48.);
        ui.p.glass(r, radius, &material, &shadows);
        ui.push_clip(r, radius);
        let body = r.inset_xy(if w >= 360. { 17. } else { 12. }, 12.);
        let (header, remaining) = body.split_top(53.);
        let (left, mid) = header.split_left(46.);
        let (middle, right) = mid.split_right(46.);
        let title = l.text("Настроить", "Customize");
        label(ui, middle, &text::TITLE_MD, title, t.ink, 0.5);
        let cancel = action(
            ui,
            id("center-cancel"),
            left.center_box(46., 46.),
            Icon::IClose,
            false,
        ) || ui.input.pressed(Key::Escape)
            || (ui.left_pressed() && !r.contains(ui.mouse));
        let apply = action(
            ui,
            id("center-apply"),
            right.center_box(46., 46.),
            Icon::ICheck,
            true,
        ) || ui.input.pressed(Key::Enter);
        let (tabs, remaining) = remaining.split_top(57.);
        let mut labels = [""; GROUPS];
        for (label, &group) in labels.iter_mut().zip(&edit.groups) {
            *label = section_title(group, l);
        }
        if ui.segmented(
            id("center-editor-tabs"),
            tabs.inset_xy(0., 6.),
            &labels[..edit.groups.len()],
            &mut edit.tab,
        ) {
            edit.select_tab();
        }
        let (list, footer) = remaining.split_bottom(if h >= 350. { 84. } else { 52. });
        edit.rows(self, list.inset_xy(0., 2.));
        let ui = &mut self.ui;
        let group = edit.groups[edit.tab];
        let (tip, buttons) = footer.split_bottom(46.);
        let reset = l.text("По умолчанию", "Reset Section");
        if ui
            .button(
                id("center-revert"),
                buttons.center_box(buttons.w.min(220.), 44.),
                reset,
                ButtonKind::Ghost,
                ButtonSize::Md,
                Some(Icon::IRefresh),
            )
            .clicked
        {
            edit.draft.0[group] = self.center_layout.original.0[group].clone();
            edit.select_tab();
        }
        let tip_text = if group == NOTICES {
            l.text(
                "Настройки действуют на новые и старые события",
                "Applies to current and future alerts",
            )
        } else if group == BUTTONS {
            l.text(
                "До четырёх кнопок · тяните за ручку",
                "Up to four buttons · drag to reorder",
            )
        } else if phone {
            l.text(
                "Тяните за ручку, чтобы изменить порядок",
                "Drag a handle to change the order",
            )
        } else {
            l.text(
                "Перетащите или используйте Shift + ↑ ↓",
                "Drag or press Shift + ↑ ↓",
            )
        };
        let title = edit.error.as_deref().unwrap_or(tip_text);
        if tip.h >= 20. || edit.error.is_some() {
            label(
                ui,
                tip,
                &text::LABEL_SM,
                title,
                if edit.error.is_some() {
                    t.danger
                } else {
                    t.ink_muted
                },
                0.5,
            );
        }
        ui.pop_clip();
        ui.p.pop_transform();
        ui.p.pop_opacity();
        if let Some(input) = held {
            ui.resume_input(input);
        }
        if edit.close.is_none() && (cancel || apply) {
            if !cancel && let Err(err) = self.save_center(edit.draft.clone()) {
                edit.error = Some(format!(
                    "{} · {err}",
                    l.text("Не сохранено", "Could not save")
                ));
            } else {
                edit.close = Some(now);
                self.ui.anims.mark_active();
            }
        }
        self.center_layout.editor = Some(edit);
    }
}
