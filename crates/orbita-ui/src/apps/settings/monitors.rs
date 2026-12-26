//! The display map uses the same validated virtual coordinates as the
//! presenter. A drag previews a landing position without a modeset per pixel.
use super::*;
use crate::{
    anim::Ease,
    tokens::motion,
    ui::{MenuItem, id},
};
use alloc::string::String;
use orbita_video::outputs::{Aspect, Driver, Invalid, Layout, Role, SCALES, Screen};

#[derive(Default)]
pub(super) struct Panel {
    selected: Option<u8>,
    drag: Option<Drag>,
    details: bool,
    revision: u64,
}
struct Drag {
    screen: Screen,
    start: Vec2,
    next: Option<Layout>,
}

#[derive(Clone, Copy, Default)]
pub(super) struct Shape {
    dynamic: bool,
    firmware: bool,
    multiple: bool,
    details: bool,
}

impl Shape {
    pub(super) fn new(ui: &Ui, panel: &Panel) -> Self {
        let d = &ui.displays;
        Self {
            dynamic: !ui.touch && d.sinks.first().is_some_and(|s| s.driver.configurable()),
            firmware: d.sinks.first().is_some_and(|s| s.driver == Driver::Gop),
            multiple: d.sinks.len() > 1,
            details: panel.details,
        }
    }
    fn size(self, d: Design, k: &str, w: f32) -> f32 {
        let stacked = w < 420.;
        match k {
            "arrange" if self.multiple => d.map_height,
            "arrange" => d.map_height * 0.70,
            "diagnostics" => d.display_row + if self.details { 98. } else { 0. },
            "role" if self.multiple => d.display_row * if stacked { 2. } else { 1. },
            "identify" if self.multiple => d.display_row,
            "aspect" if !self.firmware => 0.,
            "resolution" | "aspect" | "zoom" | "rotate" | "fps-limit" | "hdr" if self.dynamic => {
                d.display_row + if stacked && k != "hdr" { 31. } else { 0. }
            }
            _ => 0.,
        }
    }
    pub(super) fn total(self, d: Design, w: f32) -> f32 {
        8. + d.monitors.iter().map(|k| self.size(d, k, w)).sum::<f32>()
    }
}

#[derive(Clone, Copy)]
struct Transform {
    origin: Vec2,
    ratio: f32,
}
impl Transform {
    fn new(r: Rect, l: &Layout) -> Self {
        let (w, h) = l.size();
        let ratio = ((r.w - 32.) / (w.max(1) as f32))
            .min((r.h - 28.) / (h.max(1) as f32))
            .max(0.001);
        let origin = r
            .center()
            .sub(Vec2::new(w as f32, h as f32).scale(ratio * 0.5));
        Self { origin, ratio }
    }
    fn rect(self, s: Screen) -> Rect {
        let r = s.rect();
        Rect::new(
            self.origin.x + r.x as f32 * self.ratio,
            self.origin.y + r.y as f32 * self.ratio,
            r.width as f32 * self.ratio,
            r.height as f32 * self.ratio,
        )
    }
}

fn write(ui: &mut Ui, r: Rect, label: &str, ink: Color, small: bool, align: f32) {
    let style = if small {
        &text::BODY_SM
    } else {
        &text::LABEL_MD
    };
    let short = ui.p.ellipsize(style, label, r.w.max(1.));
    ui.p.text_in(r, style, &short, ink, align);
    if short != label && ui.hovering(r) {
        ui.show_tooltip(label, r);
    }
}

fn request(cx: &mut AppCx, next: Result<Layout, Invalid>) {
    if let Err(reason) = next.and_then(|l| cx.ui.trial_displays(l)) {
        let l = cx.settings.language;
        let message = match reason {
            Invalid::Budget => l.text(
                "Снизьте разрешение одного из экранов",
                "Reduce the resolution of one display",
            ),
            Invalid::Placement => {
                l.text("Оставьте один экран главным", "Keep one display as primary")
            }
            Invalid::Hdr => l.text(
                "Для HDR нужны совместимый экран и драйвер",
                "HDR needs a compatible display and driver",
            ),
            _ => l.text("Режим недоступен", "This mode is unavailable"),
        };
        cx.requests.push(Request::Notify(Notice::new(
            l.text("Экраны", "Displays"),
            message,
            Status::Warning,
        )));
    }
}

fn bezel(
    cx: &mut AppCx,
    cache: &mut wallpaper::PreviewCache,
    r: Rect,
    selected: f32,
    main: bool,
    phone: bool,
) {
    let t = cx.ui.theme;
    let edge = cx.ui.settings_design.bezel.min(r.w.min(r.h) * 0.12);
    let rounded = if phone {
        r.w * 0.23
    } else {
        (r.h * 0.09).clamp(2., 9.)
    };
    let rim = Color::rgb_hex(0x202637).mix(t.accent_line, selected);
    cx.ui.p.rect(r, rounded, Paint::Solid(rim));
    let face = r.inset(edge);
    let radius = (rounded - edge).max(0.);
    if cx.settings.wallpaper.preview_png().is_some() {
        cx.ui
            .p
            .wallpaper_preview(face, radius, t.accent, cx.settings.wallpaper, cache);
    } else {
        cx.ui
            .p
            .rect(face, radius, Paint::linear(146., t.amb_indigo, t.accent));
    }
    if phone {
        let notch = Rect::new(
            face.center().x - face.w * 0.18,
            face.y + 2.,
            face.w * 0.36,
            3.,
        );
        cx.ui.p.rect(notch, 2., Paint::Solid(rim));
        cx.ui.p.rect(
            Rect {
                y: face.bottom() - 4.,
                h: 1.5,
                ..notch
            },
            1.,
            Paint::Solid(Color::WHITE),
        );
    } else if main && r.w > 32. {
        // A short highlighted menu bar marks the primary even when an
        // unselected monitor is also tinted by the user's wallpaper.
        let strip = Rect::new(face.x + 3., face.y + 3., face.w - 6., 4.);
        cx.ui
            .p
            .rect(strip, 2., Paint::Solid(Color::WHITE.percent(0.91)));
    }
}

impl SettingsApp {
    fn single_monitor(&mut self, cx: &mut AppCx, r: Rect) {
        let t = cx.ui.theme;
        let l = cx.settings.language;
        let actual = cx.ui.displays.active.screen(cx.ui.displays.active.primary);
        let (w, h) = actual.map_or((cx.ui.input.width, cx.ui.input.height), |s| {
            (s.mode.width, s.mode.height)
        });
        let ratio = w as f32 / h.max(1) as f32;
        let height = (r.h - 24.)
            .min(if cx.ui.touch { 108. } else { 82. })
            .min((r.w * 0.34) / ratio.max(0.1));
        let width = (height * ratio).max(30.);
        let frame = Rect::new(r.x + 18., r.center().y - height * 0.5, width, height);
        bezel(
            cx,
            &mut self.wallpaper_previews,
            frame,
            0.,
            false,
            cx.ui.touch,
        );
        let x = frame.right() + 18.;
        let line = Rect::new(x, r.center().y - 26., r.right() - x - 13., 26.);
        let label: String = if cx.ui.touch {
            l.text("Экран телефона", "Phone screen").into()
        } else if let Some(sink) = cx
            .ui
            .displays
            .sinks
            .first()
            .filter(|s| s.driver == Driver::Virtio)
        {
            sink.name.clone()
        } else {
            l.text("Основной экран", "Primary display").into()
        };
        write(cx.ui, line, &label, t.ink, false, 0.);
        let subtitle =
            if let Some(s) = actual.filter(|_| cx.ui.displays.sinks[0].driver == Driver::Virtio) {
                format!("{w} × {h}  ·  {} {}", s.mode.refresh_hz, l.text("Гц", "Hz"))
            } else {
                format!("{w} × {h}")
            };
        write(
            cx.ui,
            Rect {
                y: line.bottom(),
                ..line
            },
            &subtitle,
            t.ink_muted,
            true,
            0.,
        );
    }

    fn map(&mut self, cx: &mut AppCx, r: Rect, key: u64) {
        let t = cx.ui.theme;
        let map = r.inset_xy(9., 4.);
        let bg = if t.mode == ThemeMode::Light {
            t.surface_sunken.mix(t.accent, 0.035)
        } else {
            t.surface_base
        };
        cx.ui
            .p
            .rect(map, cx.ui.settings_design.radius * 0.7, Paint::Solid(bg));
        cx.ui.push_clip(map, cx.ui.settings_design.radius * 0.7);
        let layout = &cx.ui.displays.active;
        let transform = Transform::new(map, layout);
        let mut items = [None; orbita_video::outputs::MAX_HEADS];
        let primary = layout.primary;
        let mirror = layout.screens.iter().any(|s| s.role == Role::Mirror);
        for (item, s) in items.iter_mut().zip(layout.extended()) {
            *item = Some(s);
        }
        let draggable = items[1].is_some();
        let mut released = None;
        for s in items.into_iter().flatten() {
            let widget = id2(key, u64::from(s.id));
            let frame = transform.rect(s).inset(2.);
            let resp = cx.ui.interact(widget, frame);
            if resp.hovered {
                cx.ui.cursor = if draggable {
                    CursorKind::Move
                } else {
                    CursorKind::Hand
                };
            }
            if resp.pressed {
                self.monitors.selected = Some(s.id);
                if draggable {
                    self.monitors.drag = Some(Drag {
                        screen: s,
                        start: cx.ui.mouse,
                        next: None,
                    });
                }
            }
            if let Some(drag) = self.monitors.drag.as_mut().filter(|d| d.screen.id == s.id) {
                let delta = cx.ui.mouse.sub(drag.start);
                if resp.down {
                    cx.ui.cursor = CursorKind::Move;
                    if delta.length() > 5. {
                        let wanted = delta.scale(1. / transform.ratio);
                        let d = &cx.ui.displays;
                        drag.next = d
                            .active
                            .moved(
                                &d.sinks,
                                s.id,
                                s.x as i32 + wanted.x as i32,
                                s.y as i32 + wanted.y as i32,
                            )
                            .ok()
                            .filter(|new| *new != d.active);
                    } else {
                        drag.next = None;
                    }
                } else {
                    if cx.ui.left_released() {
                        released = drag.next.take();
                    }
                    self.monitors.drag = None;
                }
            }
            let active = self.monitors.selected == Some(s.id);
            let hot = cx.ui.anim(
                id2(widget, 50),
                if active {
                    1.
                } else if resp.hovered {
                    0.38
                } else {
                    0.
                },
                motion::FAST,
                Ease::Out,
            );
            if hot > 0.01 {
                cx.ui
                    .p
                    .rect(frame.inset(-2.), 10., Paint::Solid(t.accent_soft.fade(hot)));
            }
            let dragging = self
                .monitors
                .drag
                .as_ref()
                .is_some_and(|d| d.screen.id == s.id && d.next.is_some());
            if dragging {
                cx.ui.p.push_opacity(0.38);
            }
            bezel(
                cx,
                &mut self.wallpaper_previews,
                frame,
                hot,
                s.id == primary,
                false,
            );
            let number = if mirror && s.id == primary {
                let mut n = format!("{}", s.id + 1);
                for m in cx
                    .ui
                    .displays
                    .active
                    .screens
                    .iter()
                    .filter(|m| m.role == Role::Mirror)
                {
                    n.push_str(&format!(" · {}", m.id + 1));
                }
                n
            } else {
                format!("{}", s.id + 1)
            };
            let st = if frame.h < 64. {
                &text::LABEL_MD
            } else {
                &text::TITLE_LG
            };
            let side = if frame.h < 64. { 24. } else { 40. };
            let center = frame.center_box(
                (cx.ui.p.measure(st, &number) + 22.)
                    .max(side)
                    .min(frame.w.max(1.)),
                side.min(frame.h.max(1.)),
            );
            cx.ui.p.rect(
                center,
                center.h * 0.5,
                Paint::Solid(Color::BLACK.percent(0.52)),
            );
            cx.ui.p.text_in(center, st, &number, Color::WHITE, 0.5);
            if dragging {
                cx.ui.p.pop_opacity();
            }
        }
        if let Some(drag) = &self.monitors.drag
            && let Some(next) = &drag.next
        {
            let s = drag.screen;
            let new = Transform::new(map, next);
            for panel in next.extended() {
                let to = new.rect(panel).inset(1.);
                cx.ui.p.stroke_rect(
                    to,
                    8.,
                    2.,
                    if panel.id == s.id {
                        t.accent_line
                    } else {
                        t.ink_muted
                    },
                );
            }
            let ghost = transform
                .rect(s)
                .inset(2.)
                .translate(cx.ui.mouse.sub(drag.start));
            cx.ui.p.rect_ex(
                ghost,
                Radii::all(8.),
                Paint::Solid(t.accent.with_alpha(0.75)),
                1.5,
                t.on_accent,
            );
            cx.ui.p.text_in(
                ghost,
                &text::TITLE_LG,
                &format!("{}", s.id + 1),
                t.on_accent,
                0.5,
            );
        }
        cx.ui.pop_clip();
        if let Some(next) = released {
            request(cx, Ok(next));
        }
    }

    fn monitor_role(&mut self, cx: &mut AppCx, r: Rect, key: u64, screen: Screen) {
        let l = cx.settings.language;
        let stacked = r.w < 420.;
        let inner = r.inset_xy(14., 0.);
        let a = if stacked {
            Rect {
                h: r.h / 2.,
                ..inner
            }
        } else {
            Rect {
                w: (inner.w - 10.) * 0.5,
                ..inner
            }
        };
        let b = if stacked {
            a.translate(Vec2::new(0., a.h))
        } else {
            a.translate(Vec2::new(a.w + 10., 0.))
        };
        let key2 = id2(key, 9);
        let name = |m: &orbita_video::outputs::Sink| format!("{}  ·  {}", m.id + 1, m.name);
        let panel = cx
            .ui
            .displays
            .sinks
            .iter()
            .find(|s| s.id == screen.id)
            .unwrap();
        let short = cx.ui.p.ellipsize(&text::BODY_MD, &name(panel), a.w - 44.);
        if let Some(i) = cx
            .ui
            .select_generated(key, a.center_box(a.w, 36.), &short, false, |ui| {
                ui.displays
                    .sinks
                    .iter()
                    .map(|s| {
                        MenuItem::new(&name(s), Some(Icon::IDisplay)).checked(s.id == screen.id)
                    })
                    .collect()
            })
        {
            self.monitors.selected = cx.ui.displays.sinks.get(i).map(|s| s.id);
        }
        let primary = cx.ui.displays.active.primary == screen.id;
        let labels = [
            l.text("Главный экран", "Main display"),
            l.text("Расширение", "Extend"),
            l.text("Дублировать", "Mirror"),
            l.text("Выключен", "Disabled"),
        ];
        let current = if primary { 0 } else { screen.role as usize + 1 };
        let role = |layout: &Layout, sinks: &[orbita_video::outputs::Sink], i| match i {
            0 => layout
                .edit(sinks, screen.id, |s| s.role = Role::Extend)?
                .with_primary(sinks, screen.id),
            1 if primary => layout
                .extended()
                .find(|s| s.id != screen.id)
                .ok_or(Invalid::Placement)
                .and_then(|s| layout.with_primary(sinks, s.id)),
            1..=3 => layout.edit(sinks, screen.id, |s| {
                s.role = [Role::Extend, Role::Mirror, Role::Off][i - 1]
            }),
            _ => Err(Invalid::Mode),
        };
        if let Some(i) =
            cx.ui
                .select_generated(key2, b.center_box(b.w, 36.), labels[current], false, |ui| {
                    labels
                        .iter()
                        .enumerate()
                        .map(|(i, label)| {
                            let mut item = MenuItem::new(label, None).checked(i == current);
                            item.disabled =
                                role(&ui.displays.active, &ui.displays.sinks, i).is_err();
                            item
                        })
                        .collect()
                })
        {
            let d = &cx.ui.displays;
            request(cx, role(&d.active, &d.sinks, i));
        }
    }

    fn monitor_control(&mut self, cx: &mut AppCx, r: Rect, key: u64, s: Screen, kind: &str) {
        let t = cx.ui.theme;
        let l = cx.settings.language;
        let stacked = r.w < 420. && kind != "hdr";
        let target = if stacked {
            Rect::new(r.x + 14., r.bottom() - 45., r.w - 28., 36.)
        } else {
            let width = cx.ui.settings_design.control.min((r.w * 0.48).max(110.));
            Rect::new(r.right() - 14. - width, r.center().y - 18., width, 36.)
        };
        let row = if stacked {
            Rect { h: r.h - 44., ..r }
        } else {
            r
        };
        let width = if stacked {
            r.w - 64.
        } else {
            target.x - r.x - 56.
        };
        let (icon, title) = match kind {
            "resolution" => (Icon::IFit, l.text("Разрешение", "Resolution")),
            "aspect" => (Icon::IFit, l.text("Пропорции панели", "Panel aspect ratio")),
            "zoom" => (Icon::IZoomIn, l.text("Масштаб экрана", "Display scale")),
            "fps-limit" => (Icon::ISpeed, l.text("Лимит кадров", "Frame rate limit")),
            "rotate" => (Icon::IRotate, l.text("Поворот", "Rotation")),
            _ => (Icon::IPalette, "HDR"),
        };
        let panel = cx.ui.displays.sinks.iter().find(|m| m.id == s.id).unwrap();
        let (hdr, supports_hdr, native) = (panel.hdr10, panel.supports_hdr(), panel.native);
        let side = Rect::new(row.x + 16., row.center().y - 10., 20., 20.);
        cx.ui.icon(
            icon,
            side,
            if cx.ui.settings_design.color {
                t.accent_text
            } else {
                t.ink_muted
            },
        );
        write(
            cx.ui,
            Rect::new(side.right() + 12., row.y, width, row.h),
            title,
            t.ink,
            false,
            0.,
        );
        let inactive = if s.role == Role::Off {
            Some(l.text("Выключен", "Off"))
        } else if kind == "hdr" && !supports_hdr {
            Some(if hdr {
                l.text("Драйвер выводит SDR", "SDR driver")
            } else {
                l.text("Не поддерживается", "Not supported")
            })
        } else if kind == "zoom" && s.role == Role::Mirror {
            Some(l.text("По главному экрану", "Match primary"))
        } else {
            None
        };
        if let Some(label) = inactive {
            write(cx.ui, target, label, t.ink_muted, true, 1.);
            return;
        }
        let adjust = |ui: &Ui, edit: fn(&mut Screen, u16), value: u16| {
            ui.displays
                .active
                .edit(&ui.displays.sinks, s.id, |p| edit(p, value))
        };
        let next = match kind {
            "resolution" => {
                let label = format!("{} × {}", s.mode.width, s.mode.height);
                cx.ui
                    .select_generated(key, target, &label, false, |ui| {
                        let panel = ui.displays.sinks.iter().find(|m| m.id == s.id).unwrap();
                        panel
                            .modes
                            .iter()
                            .map(|&mode| {
                                let preferred = if mode == native {
                                    l.text("  ·  Рекомендуется", "  ·  Recommended")
                                } else {
                                    ""
                                };
                                let mut item = MenuItem::new(
                                    &format!("{} × {}{preferred}", mode.width, mode.height),
                                    None,
                                )
                                .checked(mode == s.mode);
                                item.disabled = ui
                                    .displays
                                    .active
                                    .edit(&ui.displays.sinks, s.id, |p| p.mode = mode)
                                    .is_err();
                                item
                            })
                            .collect()
                    })
                    .and_then(|i| {
                        let d = &cx.ui.displays;
                        let mode = *d.sinks.iter().find(|m| m.id == s.id)?.modes.get(i)?;
                        Some(d.active.edit(&d.sinks, s.id, |p| p.mode = mode))
                    })
            }
            "hdr" => {
                let mut value = s.hdr;
                let button = Rect::new(target.right() - 44., r.center().y - 13., 44., 26.);
                cx.ui.toggle(key, button, &mut value);
                (value != s.hdr).then(|| {
                    cx.ui
                        .displays
                        .active
                        .edit(&cx.ui.displays.sinks, s.id, |p| p.hdr = value)
                })
            }
            "aspect" => {
                let ru = l == Language::Russian;
                let choose = |ui: &Ui, a: Aspect| {
                    ui.displays
                        .active
                        .edit(&ui.displays.sinks, s.id, |p| p.aspect = a)
                };
                cx.ui
                    .select_generated(key, target, s.aspect.label(ru), false, |ui| {
                        Aspect::CHOICES
                            .iter()
                            .map(|&a| {
                                let mut item =
                                    MenuItem::new(a.label(ru), None).checked(s.aspect == a);
                                item.disabled = choose(ui, a).is_err();
                                item
                            })
                            .collect()
                    })
                    .and_then(|i| Aspect::CHOICES.get(i))
                    .map(|&a| choose(cx.ui, a))
            }
            "zoom" => {
                let set = |p: &mut Screen, v| p.scale = v;
                cx.ui
                    .select_generated(key, target, &format!("{}%", s.scale), false, |ui| {
                        SCALES
                            .iter()
                            .map(|&step| {
                                let mut item = MenuItem::new(&format!("{step}%"), None)
                                    .checked(step == s.scale);
                                item.disabled = adjust(ui, set, step).is_err();
                                item
                            })
                            .collect()
                    })
                    .and_then(|i| SCALES.get(i))
                    .map(|&v| adjust(cx.ui, set, v))
            }
            "fps-limit" => {
                let hz = s.mode.refresh_hz;
                let steps = [
                    0, 15, 24, 30, 45, 48, 50, 60, 72, 75, 90, 100, 120, 144, 165, 180, 200, 240,
                ];
                let label = |fps| {
                    if fps == 0 {
                        format!("{} · {hz} FPS", l.text("Авто", "Auto"))
                    } else {
                        format!("{fps} FPS")
                    }
                };
                cx.ui
                    .select_generated(key, target, &label(s.fps), false, |_| {
                        steps
                            .iter()
                            .take_while(|&&n| n <= hz)
                            .map(|&n| MenuItem::new(&label(n), None).checked(n == s.fps))
                            .collect()
                    })
                    .and_then(|i| steps.get(i))
                    .map(|&n| adjust(cx.ui, |p, v| p.fps = v as u8, n.into()))
            }
            "rotate" => cx
                .ui
                .select(
                    key,
                    target,
                    &["0°", "90°", "180°", "270°"],
                    s.rotation as usize / 90,
                )
                .map(|i| adjust(cx.ui, |p, v| p.rotation = v, (i * 90) as u16)),
            _ => None,
        };
        if let Some(plan) = next {
            request(cx, plan)
        }
    }

    fn monitor_details(&mut self, cx: &mut AppCx, r: Rect, key: u64) {
        let t = cx.ui.theme;
        let l = cx.settings.language;
        let line = Rect {
            h: cx.ui.settings_design.display_row,
            ..r
        };
        let trigger = cx.ui.interact(key, line);
        if trigger.hovered {
            cx.ui.cursor = CursorKind::Hand;
        }
        if trigger.clicked {
            self.monitors.details = !self.monitors.details;
        }
        let icon = if self.monitors.details {
            Icon::IChevU
        } else {
            Icon::IChevD
        };
        cx.ui.icon(
            Icon::IInfo,
            Rect::new(line.x + 16., line.center().y - 10., 20., 20.),
            t.ink_muted,
        );
        let label = l.text("Сведения об экране", "Display information");
        let ink = if trigger.hovered {
            t.accent_text
        } else {
            t.ink
        };
        write(
            cx.ui,
            Rect::new(line.x + 48., line.y, line.w - 86., line.h),
            label,
            ink,
            false,
            0.,
        );
        cx.ui.icon(
            icon,
            Rect::new(line.right() - 34., line.center().y - 8., 16., 16.),
            t.ink_muted,
        );
        if !self.monitors.details {
            return;
        }
        let info = cx.sys.info();
        let timing = format!(
            "{:.0} {}  ·  {:.1} {}",
            cx.stats.fps,
            l.text("обн/с", "updates/s"),
            cx.stats.cpu_ms + cx.stats.gpu_ms,
            l.text("мс", "ms")
        );
        for (i, (k, v)) in [
            (l.text("Адаптер", "Adapter"), info.gpu.as_str()),
            (l.text("Рендер", "Renderer"), info.renderer.as_str()),
            (l.text("Кадр", "Frame"), timing.as_str()),
        ]
        .into_iter()
        .enumerate()
        {
            let row = Rect::new(r.x + 16., line.bottom() + i as f32 * 28., r.w - 32., 28.);
            let (label, value) = row.split_left(82.);
            write(cx.ui, label, k, t.ink_muted, true, 0.);
            write(cx.ui, value, v, t.ink, true, 1.);
        }
    }

    pub(super) fn output_summary(&mut self, cx: &mut AppCx, g: Rect) {
        let d = cx.ui.settings_design;
        let shape = Shape::new(cx.ui, &self.monitors);
        let l = cx.settings.language;
        let state = &cx.ui.displays;
        if self.monitors.revision != state.revision {
            self.monitors.drag = None;
            self.monitors.revision = state.revision;
        }
        let current = self
            .monitors
            .selected
            .and_then(|i| state.active.screen(i))
            .or_else(|| state.active.screen(state.active.primary));
        self.monitors.selected = current.map(|s| s.id);
        let mut y = g.y + 4.;
        for k in d.monitors.iter() {
            let height = shape.size(d, k, g.w);
            if height <= 0. {
                continue;
            }
            let r = Rect::new(g.x, y, g.w, height);
            let key = id2(cx.id("monitor-panel"), id(k));
            if y > g.y + 4. && k != "identify" {
                divider(cx.ui, g, y);
            }
            y += height;
            match k {
                "arrange" if shape.multiple => self.map(cx, r, key),
                "arrange" => self.single_monitor(cx, r),
                "identify" => {
                    let width = if r.w < 380. { 112. } else { 142. };
                    let button = Rect::new(r.right() - 14. - width, r.center().y - 17., width, 34.);
                    let label = l.text("Определить", "Identify");
                    let text = if r.w < 470. {
                        l.text("Порядок экранов", "Arrangement")
                    } else {
                        l.text(
                            "Перетащите экраны, чтобы разместить их",
                            "Drag displays to arrange them",
                        )
                    };
                    write(
                        cx.ui,
                        Rect::new(r.x + 16., r.y, r.w - width - 44., r.h),
                        text,
                        cx.ui.theme.ink_muted,
                        true,
                        0.,
                    );
                    if cx
                        .ui
                        .button(
                            key,
                            button,
                            label,
                            ButtonKind::Neutral,
                            ButtonSize::Sm,
                            None,
                        )
                        .clicked
                    {
                        cx.ui.displays.identify_until = cx.ui.now + 3.;
                    }
                }
                "diagnostics" => self.monitor_details(cx, r, key),
                "role" => {
                    if let Some(s) = current {
                        self.monitor_role(cx, r, key, s);
                    }
                }
                _ => {
                    if let Some(s) = current {
                        self.monitor_control(cx, r, key, s, k);
                    }
                }
            }
        }
    }
}
