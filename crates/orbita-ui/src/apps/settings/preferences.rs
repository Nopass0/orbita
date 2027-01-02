//! Desktop and display panels. Sizing and hit targets are derived from the
//! same layout, including when a document reorders or hides a group.
use super::*;
use crate::{
    apps::{AppKind, ShellDesign, draw_app_icon, icon_pack::{Target, documents}},
    shell::timezone::{NightHours, hh_mm},
    ui::MenuItem,
};

#[derive(Clone, Copy)]
struct Metrics {
    monitor_height: f32,
    control: f32,
    stacked: bool,
    gap: f32,
    touch: f32,
}

impl Metrics {
    fn new(d: Design, width: f32, touch: bool) -> Self {
        Self {
            monitor_height: monitors::Shape::default().total(d, width),
            stacked: width < d.control + 268.,
            control: d.control,
            gap: d.spacing,
            touch: if touch { d.touch } else { 38. },
        }
    }

    fn line(self) -> f32 {
        if self.stacked { self.touch + 54. } else { 64. }
    }

    fn size(self, key: &str, scheduled: bool) -> f32 {
        let line = self.line();
        match key {
            "panel" => 126. + line,
            "launcher" => line + 8.,
            "dock" => line + 136.,
            "pointer" => line * 2. + 8.,
            "sounds" => 72.,
            "icons" => line * 3. + 3. * self.touch + 48.,
            "interface" => {
                if self.stacked {
                    self.touch * 2. + 10.
                } else {
                    self.touch
                }
            }
            "monitor" => self.monitor_height,
            "frequency" => 72. + line,
            "brightness" | "sensors" => line + 8.,
            "adaptive" | "auto-rotate" | "haptics" | "idle-dim" => 72.,
            "battery" => 78.,
            "night-light" => line + 72. + if scheduled { self.touch + 24. } else { 0. },
            "scale" => line + 8.,
            _ => unreachable!(),
        }
    }

    fn total(self, keys: impl Iterator<Item = &'static str>, scheduled: bool) -> f32 {
        46. + keys
            .map(|k| self.size(k, scheduled) + self.gap)
            .sum::<f32>()
    }

    fn row(self, ui: &mut Ui, g: Rect, y: f32, title: &str, value: Option<&str>) -> Rect {
        let ink = ui.theme.ink;
        let (tx, control) = if self.stacked {
            (
                Rect::new(g.x + 16., y + 4., g.w - 32., 34.),
                Rect::new(g.x + 14., y + 39., g.w - 28., self.touch),
            )
        } else {
            (
                Rect::new(g.x + 16., y, g.w - self.control - 48., 64.),
                Rect::new(
                    g.right() - self.control - 16.,
                    y + 32. - self.touch / 2.,
                    self.control,
                    self.touch,
                ),
            )
        };
        let reserved = value.map_or(0., |s| ui.p.measure(&text::MONO_SM, s) + 12.);
        ui.p.text_in(
            Rect {
                w: (tx.w - reserved).max(1.),
                ..tx
            },
            &text::LABEL_MD,
            title,
            ink,
            0.,
        );
        if let Some(value) = value {
            ui.p.text_in(tx, &text::MONO_SM, value, ui.theme.ink_muted, 1.);
        }
        control
    }
}

fn visible(slot: &str, touch: bool, devices: &orbita_mobile::Devices) -> bool {
    let sample = devices.sensors.as_ref();
    match slot {
        "battery" => devices.battery.is_some(),
        "adaptive" => sample.is_some_and(|s| s.lux.is_some()),
        "auto-rotate" => touch && sample.is_some_and(|s| s.acceleration.is_some()),
        "haptics" => devices.vibrator.is_some(),
        "idle-dim" => touch,
        "sensors" => sample.is_some(),
        _ => true,
    }
}

pub(super) fn height(
    d: Design,
    width: f32,
    touch: bool,
    section: Section,
    scheduled: bool,
    shape: monitors::Shape,
    devices: &orbita_mobile::Devices,
) -> f32 {
    let mut m = Metrics::new(d, width, touch);
    m.monitor_height = shape.total(d, width);
    match section {
        Section::Desktop => m.total(d.desktop.iter(), false),
        Section::Display => m.total(d.display.iter().filter(|k| visible(k, touch, devices)), scheduled),
        _ => unreachable!(),
    }
}

fn toggle(ui: &mut Ui, key: u64, g: Rect, y: f32, label: &str, on: &mut bool) {
    let ink = ui.theme.ink;
    let label_box = Rect::new(g.x + 16., y, g.w - 94., 64.);
    ui.p.text_in(label_box, &text::LABEL_MD, label, ink, 0.);
    ui.toggle(key, Rect::new(g.right() - 60., y + 19., 44., 26.), on);
}

fn heading(cx: &mut AppCx, a: Rect, key: Section) {
    let t = cx.ui.theme;
    let locale = cx.ui.locale.clone();
    cx.ui.p.text_in(
        Rect { h: 34., ..a },
        &text::TITLE_LG,
        locale.section(key.key(), key.title(cx.settings.language)),
        t.ink,
        0.,
    );
}

fn percent_slider(ui: &mut Ui, key: u64, r: Rect, pixels: u8, low: u8, high: u8) -> u8 {
    let range = f32::from(high - low);
    let mut fraction = f32::from(pixels.saturating_sub(low)) / range;
    if ui.slider(key, r.center_box(r.w - 8., 24.), &mut fraction) {
        libm::roundf(fraction.clamp(0., 1.) * range) as u8 + low
    } else {
        pixels
    }
}

impl SettingsApp {
    fn panel_preview(&mut self, cx: &mut AppCx, g: Rect) {
        let t = cx.ui.theme;
        let preview = Rect::new(g.x + 10., g.y + 10., g.w - 20., 106.);
        let radius = (cx.ui.settings_design.radius - 5.).clamp(4., 14.);
        let wallpaper = cx.settings.wallpaper;
        if wallpaper.preview_png().is_some() {
            cx.ui.p.wallpaper_preview(
                preview,
                radius,
                t.accent,
                wallpaper,
                &mut self.wallpaper_previews,
            );
        } else {
            cx.ui.p.rect(
                preview,
                radius,
                Paint::linear(120., t.amb_indigo, t.amb_cyan),
            );
        }
        let taskbar = cx.settings.bottom;
        let icon = (f32::from(cx.settings.dock_size) * 0.48).clamp(16., 30.);
        let step = icon + 8.;
        let count = ((preview.w - 20.) / step) as usize;
        let count = count.clamp(1, AppKind::DOCK.len());
        let bar_w = if taskbar {
            preview.w
        } else {
            step * count as f32 + 8.
        };
        let bar = Rect::new(
            preview.center().x - bar_w / 2.,
            preview.bottom() - icon - if taskbar { 16. } else { 24. },
            bar_w,
            icon + 16.,
        );
        let start = bar.center().x - step * count as f32 / 2.;
        cx.ui.push_clip(preview, radius);
        if !taskbar {
            cx.ui.p.rect(
                Rect { h: 10., ..preview },
                0.,
                Paint::Solid(t.surface_base.percent(0.72)),
            );
        }
        cx.ui.p.rect_ex(
            bar,
            Radii::all(if taskbar { 0. } else { icon * 0.56 }),
            Paint::Solid(t.surface_base.percent(0.84)),
            1.,
            t.glass_border,
        );
        for (index, app) in AppKind::DOCK.into_iter().take(count).enumerate() {
            let tile = Rect::new(start + 4. + step * index as f32, bar.y + 8., icon, icon);
            draw_app_icon(cx.ui, app, tile, true);
        }
        cx.ui.pop_clip();
    }

    pub(super) fn desktop(&mut self, cx: &mut AppCx, a: Rect) {
        let lang = cx.settings.language;
        let design = cx.ui.settings_design;
        let m = Metrics::new(design, a.w, cx.ui.touch);
        heading(cx, a, Section::Desktop);
        let mut top = a.y + 46.;
        for slot in design.desktop.iter() {
            let g = Rect::new(a.x, top, a.w, m.size(slot, false));
            let y = g.y + 4.;
            top = g.bottom() + m.gap;
            if slot != "interface" {
                group(cx.ui, g);
            }
            let key = id2(cx.id("desktop-pref"), crate::ui::id(slot));
            match slot {
                "panel" => {
                    self.panel_preview(cx, g);
                    let target = m.row(cx.ui, g, y + 118., lang.text("Панель", "Panel"), None);
                    let mut choice = usize::from(cx.settings.bottom);
                    let options = [lang.text("Док", "Dock"), lang.text("Снизу", "Taskbar")];
                    if cx.ui.segmented(key, target, &options, &mut choice) {
                        cx.settings.bottom = choice == 1;
                    }
                }
                "launcher" => {
                    let target = m.row(
                        cx.ui,
                        g,
                        y,
                        lang.text("Меню приложений", "Applications"),
                        None,
                    );
                    let mut choice = usize::from(cx.settings.list_launcher);
                    let options = [lang.text("Сетка", "Grid"), lang.text("Список", "List")];
                    if cx.ui.segmented(key, target, &options, &mut choice) {
                        cx.settings.list_launcher = choice == 1;
                    }
                }
                "dock" => {
                    let label = format!("{} px", cx.settings.dock_size);
                    let target = m.row(
                        cx.ui,
                        g,
                        y,
                        lang.text("Значки дока", "Dock icons"),
                        Some(&label),
                    );
                    cx.settings.dock_size =
                        percent_slider(cx.ui, key, target, cx.settings.dock_size, 32, 64);
                    let second = y + m.line();
                    divider(cx.ui, g, second);
                    toggle(
                        cx.ui,
                        id2(key, 1),
                        g,
                        second,
                        lang.text("Увеличивать при наведении", "Magnify on hover"),
                        &mut cx.settings.magnify,
                    );
                    divider(cx.ui, g, second + 64.);
                    let hide = if m.stacked {
                        lang.text("Автоскрытие дока", "Auto-hide dock")
                    } else {
                        lang.text(
                            "Скрывать док при развороте окна",
                            "Hide behind maximized windows",
                        )
                    };
                    toggle(
                        cx.ui,
                        id2(key, 2),
                        g,
                        second + 64.,
                        hide,
                        &mut cx.settings.auto_hide,
                    );
                }
                "pointer" => {
                    let label = format!("{} px", cx.settings.cursor_size as u8);
                    let target = m.row(
                        cx.ui,
                        g,
                        y,
                        lang.text("Размер курсора", "Pointer size"),
                        Some(&label),
                    );
                    cx.settings.cursor_size = f32::from(percent_slider(
                        cx.ui,
                        key,
                        target,
                        cx.settings.cursor_size as u8,
                        16,
                        64,
                    ));
                    divider(cx.ui, g, y + m.line());
                    let buttons = m.row(
                        cx.ui,
                        g,
                        y + m.line(),
                        lang.text("Цвет курсора", "Pointer color"),
                        None,
                    );
                    let mut choice = usize::from(cx.settings.look.accent_cursor);
                    let options = [
                        lang.text("Обычный", "Default"),
                        lang.text("Акцент", "Accent"),
                    ];
                    if cx.ui.segmented(id2(key, 1), buttons, &options, &mut choice) {
                        cx.settings.look.accent_cursor = choice == 1;
                    }
                }
                "sounds" => {
                    let label = lang.text("Системные звуки", "System sounds");
                    if cx.settings.mixer.volume_supported() {
                        toggle(cx.ui, key, g, y, label, &mut cx.settings.sounds);
                    } else {
                        let mut value = cx.settings.output_enabled();
                        toggle(cx.ui, key, g, y, label, &mut value);
                        if value != cx.settings.output_enabled() {
                            cx.settings.set_output_enabled(value);
                        }
                    }
                }
                "icons" => {
                    let buttons = m.row(
                        cx.ui,
                        g,
                        y,
                        lang.text("Значки приложений", "App icons"),
                        None,
                    );
                    let options = [
                        lang.text("По теме", "Automatic"),
                        lang.text("Акцентные", "Tinted"),
                        lang.text("Свои", "Custom"),
                        lang.text("Светлые", "Light"),
                        lang.text("Тёмные", "Dark"),
                        lang.text("Стекло", "Clear"),
                    ];
                    let current = usize::from(cx.settings.look.icon_style).min(options.len()-1);
                    if let Some(choice) = cx.ui.select(key, buttons, &options, current) {
                        cx.settings.look.icon_style = choice as u8;
                    }
                    let tone = m.row(cx.ui,g,y+m.line(),lang.text("Режим цвета","Color mode"),None);
                    let tones=[lang.text("Авто","Auto"),lang.text("Светлый","Light"),lang.text("Тёмный","Dark")];
                    let look=&mut cx.settings.look;
                    let mut selected=usize::from(match look.icon_style {
                        3 => 1, 4 => 2, 5 | 1 => look.icon_tone, _ => 0,
                    });
                    if look.icon_style==2 {
                        let label=lang.text("Из коллекции","From collection");
                        cx.ui.p.text_in(tone,&text::LABEL_MD,label,cx.ui.theme.ink_muted,0.5);
                    } else if cx.ui.segmented(id2(key,5),tone,&tones,&mut selected) {
                        look.icon_tone=selected as u8;
                        if !matches!(look.icon_style,1 | 5) {
                            look.icon_style=[0,3,4][selected];
                        }
                    }
                    let text=format!("{}%", look.icon_size);
                    let slider=m.row(cx.ui,g,y+2.*m.line(),lang.text("Размер значков","Icon size"),Some(&text));
                    let mut k=(look.icon_size.clamp(75,115) as f32-75.)/40.;
                    if cx.ui.slider(id2(key,6),slider,&mut k) {
                        look.icon_size=(75.+k*40.+0.5) as u8;
                    }
                    let top = y + 3. * m.line() + 5.;
                    let first = Rect::new(g.x + 14., top, g.w - 28., m.touch);
                    let tile = first.center_box(28., 28.);
                    let target = Target::all().nth(self.icon_app).unwrap_or(Target::App(AppKind::Files));
                    let preview = Rect {x: first.x + 4., ..tile};
                    match target {
                        Target::App(app) => draw_app_icon(cx.ui, app, preview, false),
                        Target::File(kind) => documents::paint(cx.ui, kind, "", preview, cx.ui.theme.ink),
                    }
                    let menu = Rect {
                        x: first.x + 46.,
                        w: first.w - 46.,
                        ..first
                    };
                    if let Some(index) = cx.ui.select_generated(
                        id2(key, 1), menu, target.title(lang), false, |_| {
                            Target::all().map(|item| {
                                let title = item.title(lang);
                                let row = match item {
                                    Target::App(_) => MenuItem::new(title, Some(item.glyph())),
                                    Target::File(_) => MenuItem::new(
                                        &format!("{} · {title}", lang.text("Файл","File")),
                                        Some(item.glyph()),
                                    ),
                                };
                                row.checked(item == target)
                            }).collect()
                        },
                    ) {
                        self.icon_app = index;
                    }
                    let library = Rect::new(first.x, first.bottom() + 10., first.w, m.touch);
                    let current = cx
                        .ui
                        .app_icons
                        .installed(target)
                        .map(alloc::string::String::from);
                    let default = lang.text("Стандартный значок", "Default icon");
                    let label = match current.as_deref() {
                        None => default,
                        Some("") => lang.text("Свой значок", "Custom icon"),
                        Some(name) => name,
                    };
                    if let Some(row) =
                        cx.ui
                            .select_generated(id2(key, 4), library, label, false, |ui| {
                                self.icon_choices = ui.app_icons.names();
                                core::iter::once(
                                    MenuItem::new(default, Some(target.glyph()))
                                        .checked(current.is_none()),
                                )
                                .chain(self.icon_choices.iter().map(|name| {
                                    MenuItem::new(name, Some(Icon::IImage))
                                        .image(Some(name))
                                        .checked(current.as_ref() == Some(name))
                                }))
                                .collect()
                            })
                    {
                        if row == 0 {
                            cx.requests.push(target.request("default".into()));
                        } else if let Some(name) = self.icon_choices.get(row - 1) {
                            cx.requests.push(target.request(format!("@{name}")));
                        }
                    }
                    let input = Rect::new(first.x, library.bottom() + 10., first.w - 112., m.touch);
                    let set = Rect::new(input.right() + 8., input.y, 104., input.h);
                    let submitted = cx
                        .ui
                        .text_field(
                            id2(key, 2),
                            input,
                            &mut self.icon_path,
                            lang.text("Путь к PNG", "PNG file"),
                            None,
                        )
                        .clicked;
                    let install = cx
                        .ui
                        .button(
                            id2(key, 3),
                            set,
                            lang.text("Добавить", "Add icon"),
                            ButtonKind::Primary,
                            ButtonSize::Md,
                            None,
                        )
                        .clicked;
                    if submitted || install {
                        cx.requests
                            .push(Request::InstallIcon(self.icon_path.text.trim().into()));
                    }
                }
                "interface" => {
                    for (i, (label, action)) in [
                        (
                            lang.text("Править HTML и CSS", "Edit HTML and CSS"),
                            ShellDesign::Edit,
                        ),
                        (
                            lang.text("Вернуть стандартный вид", "Restore default layout"),
                            ShellDesign::Reset,
                        ),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        let target = if m.stacked {
                            Rect::new(g.x, g.y + i as f32 * (m.touch + 10.), g.w, m.touch)
                        } else {
                            let width = (g.w - 10.) * 0.5;
                            Rect::new(g.x + i as f32 * (width + 10.), g.y, width, m.touch)
                        };
                        if cx
                            .ui
                            .button(
                                id2(key, i as u64),
                                target,
                                label,
                                ButtonKind::Neutral,
                                ButtonSize::Md,
                                None,
                            )
                            .clicked
                        {
                            cx.requests.push(Request::ShellDesign(action));
                        }
                    }
                }
                _ => unreachable!(),
            }
        }
    }
}

impl SettingsApp {
    pub(super) fn display(&mut self, cx: &mut AppCx, a: Rect) {
        let design = cx.ui.settings_design;
        let lang = cx.settings.language;
        let mut m = Metrics::new(design, a.w, cx.ui.touch);
        m.monitor_height = monitors::Shape::new(cx.ui, &self.monitors).total(design, a.w);
        heading(cx, a, Section::Display);
        let mut top = a.y + 46.;
        let touch = cx.ui.touch;
        let devices = cx.stats.devices;
        for slot in design.display.iter().filter(|k| visible(k, touch, &devices)) {
            let scheduled = cx.settings.night_hours.is_some();
            let g = Rect::new(a.x, top, a.w, m.size(slot, scheduled));
            let y = g.y + 4.;
            top = g.bottom() + m.gap;
            let key = id2(cx.id("display-pref"), crate::ui::id(slot));
            group(cx.ui, g);
            match slot {
                "monitor" => self.output_summary(cx, g),
                "battery" => {
                    if let Some(b) = cx.stats.devices.battery {
                        let desc = crate::shell::indicators::power_text(b, lang);
                        let icon = if b.charging() { Icon::IBolt } else { Icon::IBattery };
                        cx.ui.icon(icon, Rect::new(g.x+17.,g.y+25.,28.,28.),cx.ui.theme.accent_text);
                        let (_, label) = g.split_left(46.);
                        row_label(cx.ui, label, y+2., lang.text("Питание","Power"), Some(&desc));
                    }
                }
                "sensors" => {
                    let lux = devices.sensors.and_then(|s| s.lux)
                        .map(|n| format!("{n} {}", lang.text("лк", "lx")));
                    let control = m.row(cx.ui, g, y, lang.text("Датчики", "Sensors"), lux.as_deref());
                    if cx.ui.button(
                        key, control, lang.text("Показания", "Readings"),
                        ButtonKind::Neutral, ButtonSize::Md, Some(Icon::ICompass),
                    ).clicked {
                        cx.requests.push(Request::Open(AppKind::Monitor, Some("sensors".into())));
                    }
                }
                "adaptive" | "auto-rotate" | "haptics" | "idle-dim" => {
                    let prefs = cx.ui.sensors.preferences;
                    let (current, title, enable, disable) = if slot == "haptics" {
                        (prefs.haptics, lang.text("Вибрация приложений", "App vibration"),
                         "sensors haptics on", "sensors haptics off")
                    } else if slot == "idle-dim" {
                        (prefs.idle_dim, lang.text("Затемнение через 90 с", "Dim after 90 s"),
                         "sensors idle on", "sensors idle off")
                    } else if slot == "adaptive" {
                        (prefs.automatic, lang.text("Автояркость", "Auto brightness"),
                         "sensors light auto", "sensors light manual")
                    } else {
                        (prefs.rotate, lang.text("Автоповорот", "Auto rotate"),
                         "sensors rotation auto", "sensors rotation lock")
                    };
                    let mut on = current;
                    toggle(cx.ui, key, g, y, title, &mut on);
                    if on != current {
                        cx.requests.push(Request::Devices(None, (if on { enable } else { disable }).into()));
                    }
                }
                "brightness" => {
                    let adaptive = cx.ui.sensors.preferences.automatic && visible("adaptive", touch, &devices);
                    let level = if adaptive {
                        format!("{}% / {}%", cx.ui.sensors.effective(cx.settings.brightness), cx.settings.brightness)
                    } else {
                        format!("{}%", cx.settings.brightness)
                    };
                    let title = if adaptive { lang.text("Яркость", "Brightness") }
                        else { lang.text("Яркость изображения", "Image brightness") };
                    let control = m.row(cx.ui, g, y, title, Some(&level));
                    cx.settings.brightness = percent_slider(cx.ui, key, control, cx.settings.brightness, 0, 100);
                }
                "frequency" => {
                    toggle(
                        cx.ui,
                        key,
                        g,
                        y,
                        lang.text("Счётчик обновлений", "Show update counter"),
                        &mut cx.settings.show_fps,
                    );
                    divider(cx.ui, g, y + 64.);
                    let control = m.row(
                        cx.ui,
                        g,
                        y + 64.,
                        lang.text("Частота анимаций", "Animation rate"),
                        Some(lang.text("Гц", "Hz")),
                    );
                    let rates = [30, 60, 90, 120];
                    let mut selected = rates
                        .iter()
                        .position(|&hz| hz == cx.settings.animation_hz)
                        .unwrap_or(1);
                    if cx.ui.segmented(
                        id2(key, 1),
                        control,
                        &["30", "60", "90", "120"],
                        &mut selected,
                    ) {
                        cx.settings.animation_hz = rates[selected];
                    }
                }
                "night-light" => {
                    let level = format!("{}%", cx.settings.warmth);
                    let control = m.row(
                        cx.ui,
                        g,
                        y,
                        lang.text("Ночной свет", "Night light"),
                        Some(&level),
                    );
                    cx.settings.warmth =
                        percent_slider(cx.ui, key, control, cx.settings.warmth, 0, 100);
                    let y = y + m.line();
                    divider(cx.ui, g, y);
                    let mut enabled = scheduled;
                    if cx
                        .sys
                        .clock()
                        .and_then(crate::shell::timezone::minute)
                        .is_some()
                    {
                        toggle(
                            cx.ui,
                            id2(key, 1),
                            g,
                            y,
                            lang.text("По расписанию", "Schedule"),
                            &mut enabled,
                        );
                    } else {
                        let msg =
                            lang.text("Для расписания нужны часы", "Scheduling requires a clock");
                        cx.ui.p.text_in(
                            Rect::new(g.x + 16., y, g.w - 32., 64.),
                            &text::BODY_SM,
                            msg,
                            cx.ui.theme.ink_muted,
                            0.,
                        );
                    }
                    if enabled != scheduled {
                        cx.settings.night_hours = enabled.then(NightHours::default);
                        if enabled && cx.settings.warmth == 0 {
                            cx.settings.warmth = 45;
                        }
                    }
                    if scheduled && let Some(period) = cx.settings.night_hours {
                        let width = (g.w - 40.) / 2.;
                        let mut times = [period.start(), period.end()];
                        for i in 0..2 {
                            let rect = Rect::new(
                                g.x + 14. + (width + 12.) * i as f32,
                                y + 64.,
                                width,
                                m.touch,
                            );
                            let prefix = if i == 0 {
                                lang.text("С", "From")
                            } else {
                                lang.text("До", "Until")
                            };
                            let label = format!("{prefix} {}", hh_mm(times[i]));
                            if let Some(index) = cx.ui.select_generated(
                                id2(key, 2 + i as u64),
                                rect,
                                &label,
                                false,
                                |_| {
                                    (0..48)
                                        .map(|j| {
                                            let mins = j * 30;
                                            let mut it = MenuItem::new(&hh_mm(mins), None)
                                                .checked(mins == times[i]);
                                            it.disabled = mins == times[1 - i];
                                            it
                                        })
                                        .collect()
                                },
                            ) {
                                times[i] = index as u16 * 30;
                            }
                        }
                        if let Some(next) = NightHours::new(times[0], times[1]) {
                            cx.settings.night_hours = Some(next);
                        }
                    }
                }
                "scale" => {
                    let scale = cx.ui.p.scale;
                    let current = format!("{:.0}%", scale * 100.);
                    let target = m.row(
                        cx.ui,
                        g,
                        y,
                        lang.text("Масштаб интерфейса", "UI scale"),
                        None,
                    );
                    let steps = [0, 100, 125, 150, 175, 200];
                    let choices = [
                        lang.text("Авто", "Auto"),
                        "100%",
                        "125%",
                        "150%",
                        "175%",
                        "200%",
                    ];
                    let n = steps
                        .iter()
                        .take_while(|&&n| cx.ui.fits_all(cx.ui.input.width, cx.ui.input.height, n))
                        .count();
                    if n > 1 && !cx.ui.touch {
                        let selected = steps[..n]
                            .iter()
                            .position(|&n| n == cx.settings.ui_percent)
                            .unwrap_or(0);
                        if let Some(i) = cx.ui.select(key, target, &choices[..n], selected) {
                            cx.requests.push(Request::DisplayScale(steps[i]));
                        }
                    } else {
                        let fixed = format!(
                            "{} · {current}",
                            lang.text("По размеру экрана", "Fit screen")
                        );
                        cx.ui.p.text_in(
                            target,
                            &text::BODY_MD,
                            &fixed,
                            cx.ui.theme.ink_muted,
                            if m.stacked { 0. } else { 1. },
                        );
                    }
                }
                _ => unreachable!(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_and_wide_preference_layouts_match_their_scroll_extent() {
        let d = Design::default();
        for (width, touch) in [
            (280., true),
            (320., true),
            (562., true),
            (414., false),
            (520., false),
            (920., false),
        ] {
            let m = Metrics::new(d, width, touch);
            let devices = orbita_mobile::Devices {
                battery: orbita_mobile::Battery::from_cbc("1,87,4000", true),
                sensors: Some(orbita_mobile::sensors::Snapshot {
                    acceleration: Some([0, 1000, 0]),
                    lux: Some(93),
                    ..Default::default()
                }),
                ..Default::default()
            };
            let none = orbita_mobile::Devices::default();
            assert!(!visible("haptics", touch, &none));
            assert_eq!(visible("idle-dim", touch, &none), touch);
            for key in ["sensors", "battery", "adaptive", "auto-rotate"] {
                assert!(!visible(key, touch, &none));
                assert_eq!(visible(key, touch, &devices), key != "auto-rotate" || touch);
            }
            for scheduled in [false, true] {
                let mut y = 46.;
                for name in d.display.iter().filter(|k| visible(k, touch, &devices)) {
                    assert!(m.size(name, scheduled) >= 72.);
                    y += m.size(name, scheduled) + m.gap;
                }
                assert_eq!(
                    y,
                    height(
                        d,
                        width,
                        touch,
                        Section::Display,
                        scheduled,
                        monitors::Shape::default(),
                        &devices,
                    )
                );
            }
            if width < 480. {
                assert!(m.stacked);
            }
            assert!(m.size("night-light", true) >= m.size("night-light", false) + m.touch);
            assert!(m.size("icons", false) >= m.line() + m.touch * 2. + 28.);
        }
    }
}
