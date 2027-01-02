//! Shared, capability-aware status widgets. Layout and draw consume the same
//! snapshot, including the width reserved for a transient phone alert.

use super::*;
use orbita_mobile::{Battery, Devices, Direction, Radio, Registration, Sim, Source};

#[derive(Clone, Copy)]
pub(super) enum Item {
    Power(Battery),
    Cellular(Radio),
    Wired,
    Controls,
}

impl Item {
    fn width(self, compact: bool) -> f32 {
        match self {
            Self::Power(b) => {
                if b.charging() {
                    47.
                } else {
                    37.
                }
            }
            Self::Cellular(r) if r.airplane => 21.,
            Self::Cellular(r) if r.online() && !r.access.label().is_empty() => 50.,
            Self::Cellular(_) if compact => 24.,
            Self::Cellular(r) if r.sim == Sim::Absent => 72.,
            Self::Cellular(_) => 74.,
            Self::Wired => 19.,
            Self::Controls => 22.,
        }
    }

    fn draw(
        self,
        ui: &mut Ui,
        rect: Rect,
        ink: Color,
        compact: bool,
        l: orbita_abi::appearance::Language,
        size: f32,
    ) {
        match self {
            Self::Power(b) => battery(ui, rect, b, ink, size),
            Self::Cellular(r) if r.call.is_some() && !ui.touch => {
                ui.p.rect(
                    rect.inset_xy(0., 3.),
                    12.,
                    Paint::Solid(ui.theme.success.fade(0.22)),
                );
                ui.icon(Icon::IPhone, rect.center_box(19., 19.), ui.theme.success);
            }
            Self::Cellular(r) => cellular(ui, rect, r, ink, compact, l, size),
            // The visible path in these 24 px symbols has a 20 px span.
            Self::Wired => ui.icon_w(
                Icon::IGlobe,
                rect.center_box(size * 1.2, size * 1.2),
                ink,
                1.23,
            ),
            Self::Controls => ui.icon_w(
                Icon::ITune,
                rect.center_box(size * 1.22, size * 1.22),
                ink,
                1.23,
            ),
        }
    }
}

pub(super) struct Strip {
    items: [Option<Item>; 4],
    width: f32,
    gap: f32,
    compact: bool,
}

impl Strip {
    pub(super) fn new(width: f32, order: &[usize], data: Devices, wired: bool) -> Self {
        let compact = width < 418.;
        let gap = if width < 310. {
            4.
        } else if compact {
            5.
        } else {
            7.
        };
        let mut items = [None; 4];
        let mut used = 0.;
        for (&action, out) in order.iter().zip(&mut items) {
            *out = match action {
                0 => data.radio.map(Item::Cellular),
                1 if wired && (!compact || data.radio.is_none()) => Some(Item::Wired),
                2 => data.battery.map(Item::Power),
                3 if data.radio.is_none() && data.battery.is_none() => Some(Item::Controls),
                _ => None,
            };
            if let Some(item) = out {
                if used > 0. {
                    used += gap;
                }
                used += item.width(compact);
            }
        }
        Self {
            items,
            width: used,
            gap,
            compact,
        }
    }

    pub(super) fn right_width(&self) -> f32 {
        (self.width + if self.compact { 20. } else { 24. }).max(68.)
    }

    pub(super) fn frame(&self, top: Rect) -> Rect {
        Rect::new(
            top.right() - self.width - if self.compact { 13. } else { 18. },
            top.y,
            self.width,
            top.h,
        )
    }

    pub(super) fn draw(&self, d: &mut Desktop, top: Rect, ink: Color) {
        let mut rect = self.frame(top);
        for &item in self.items.iter().flatten() {
            rect.w = item.width(self.compact);
            item.draw(
                &mut d.ui,
                rect,
                ink,
                self.compact,
                d.settings.language,
                d.skin.style.status_icon,
            );
            rect.x += rect.w + self.gap;
        }
    }
}

impl Desktop {
    pub(super) fn phone_strip(&self) -> Strip {
        Strip::new(
            self.ui.screen().w,
            &self.skin.status,
            self.stats.devices,
            self.sys.wired_link(),
        )
    }
}

fn battery(ui: &mut Ui, r: Rect, b: Battery, ink: Color, size: f32) {
    let inner = Rect::new(r.x, r.center().y - size * 0.5, r.w - 4., size).snap();
    let dark = ink.luma() > 0.56;
    let inverse = if dark {
        Color::rgb_hex(0x0a1020)
    } else {
        Color::WHITE
    };
    let active = if b.charging() {
        Color::rgb_hex(if dark { 0x46eb91 } else { 0x087643 })
    } else if b.percent <= 15 {
        Color::rgb_hex(if dark { 0xff666e } else { 0xbf2034 })
    } else {
        ink
    };
    // A constant text color over a varying background is illegible around
    // half charge. Paint the number twice with the same level clip as the fill.
    let label = format!("{}", b.percent);
    let style = tokens::TextStyle {
        size: (size * 0.79).min(13.5),
        tracking: -0.38,
        ..text::TITLE_SM
    };
    let draw = |ui: &mut Ui, fg| {
        let (area, bolt) = inner.split_right(if b.charging() { 13. } else { 0. });
        let area = if b.charging() {
            area.translate(Vec2::new(2., 0.))
        } else {
            area
        };
        ui.p.text_in(area, &style, &label, fg, 0.5);
        if b.charging() {
            ui.icon(
                Icon::IBolt,
                bolt.center_box(15., 15.).translate(Vec2::new(-1.4, 0.)),
                fg,
            );
        }
    };
    let alpha = if dark { 0.32 } else { 0.19 };
    ui.p.rect(inner, 5.2, Paint::Solid(ink.fade(alpha)));
    ui.p.rect(
        Rect::new(inner.right() + 1.3, inner.center().y - 3., 2., 6.),
        1.,
        Paint::Solid(ink.fade(0.68)),
    );
    draw(ui, ink);
    if b.percent > 0 {
        ui.p.push_clip(
            Rect {
                w: inner.w * b.percent.min(100) as f32 / 100.,
                ..inner
            },
            0.,
        );
        ui.p.rect(inner, 5.2, Paint::Solid(active));
        draw(ui, inverse);
        ui.p.pop_clip();
    }
    if b.source == Source::Firmware {
        ui.p.rect(
            Rect::new(inner.x + 7., inner.bottom() + 2., inner.w - 14., 1.5),
            0.75,
            Paint::Solid(ink.fade(0.7)),
        );
    }
}

fn cellular(
    ui: &mut Ui,
    r: Rect,
    radio: Radio,
    ink: Color,
    compact: bool,
    l: orbita_abi::appearance::Language,
    size: f32,
) {
    if radio.airplane {
        ui.icon(Icon::IPlane, r.center_box(size * 1.16, size * 1.16), ink);
        return;
    }
    let label = if radio.online() {
        let count = radio.bars();
        let base = math::round(r.center().y + size * 0.5);
        for i in 0..4 {
            let height = math::round(size * (i + 1) as f32 / 4.);
            let rect = Rect::new(r.x + 1. + i as f32 * 5.5, base - height, 3.75, height);
            let bright = count.is_some_and(|n| n > i);
            ui.p.rect(
                rect,
                1.4,
                Paint::Solid(if bright { ink } else { ink.fade(0.35) }),
            );
        }
        radio.access.label()
    } else {
        let glyph = match radio.sim {
            Sim::Absent => Icon::ISimMissing,
            Sim::Locked => Icon::ILock,
            _ => Icon::ISignal,
        };
        let (symbol, _) = r.split_left(22.);
        ui.icon_w(glyph, symbol.center_box(size * 1.18, size * 1.18), ink, 1.2);
        if compact {
            return;
        }
        short_state(radio, l)
    };
    if !label.is_empty() {
        let (_, text_area) = r.split_left(23.);
        let font = tokens::TextStyle {
            size: if radio.online() { size.min(16.) } else { 11.5 },
            tracking: -0.24,
            ..text::TITLE_SM
        };
        ui.p.text_in(text_area, &font, label, ink, 0.5);
    }
}

fn short_state(r: Radio, l: orbita_abi::appearance::Language) -> &'static str {
    if r.airplane {
        return l.text("Режим полёта", "Airplane mode");
    }
    match r.sim {
        Sim::Absent => l.text("Нет SIM", "No SIM"),
        Sim::Locked => "PIN",
        Sim::Ready if r.registration == Registration::Searching => l.text("Поиск", "Search"),
        _ => l.text("Нет сети", "Offline"),
    }
}

pub(crate) fn power_text(b: Battery, l: orbita_abi::appearance::Language) -> String {
    let label = match b.direction {
        Direction::Charging => l.text("Заряжается", "Charging"),
        Direction::Idle if b.percent == 100 => l.text("Заряжен", "Charged"),
        Direction::Discharging => l.text("От батареи", "On battery"),
        _ => l.text("Аккумулятор", "Battery"),
    };
    let origin = match b.source {
        Source::Firmware => l.text(" · при загрузке", " · at boot"),
        Source::Simulated => " · VM",
        _ => "",
    };
    format!("{label} · {}%{origin}", b.percent)
}

pub(crate) fn radio_text(r: Radio, l: orbita_abi::appearance::Language) -> String {
    if !r.online() {
        return short_state(r, l).into();
    }
    let name = if r.operator.as_str().is_empty() {
        l.text("Сеть", "Network")
    } else {
        r.operator.as_str()
    };
    let mut s = format!("{name} {}", r.access.label());
    if r.registration == Registration::Roaming {
        s.push_str(l.text(" · Роуминг", " · Roaming"));
    }
    if let Some(strength) = r.dbm {
        s.push_str(&format!(" · {strength} dBm"));
    }
    s
}

pub(super) fn tray(d: &mut Desktop, action: usize, rx: &mut f32, cy: f32, min_x: f32) {
    let item = match action {
        5 => d.stats.devices.radio.map(Item::Cellular),
        6 => d.stats.devices.battery.map(Item::Power),
        _ => None,
    };
    let Some(item) = item else { return };
    let compact = d.ui.screen().w < 850.;
    let w = item.width(compact);
    if *rx < min_x + w + 16. {
        return;
    }
    *rx -= w + 16.;
    let bounds = Rect::new(*rx, cy, w + 16., 30.);
    let key = id2(id("device-tray"), action as u64);
    let hit = d.ui.interact(key, bounds);
    let k = d.ui.hover_t(key, hit.hovered);
    let t = d.ui.theme;
    let l = d.settings.language;
    d.ui.p
        .rect(bounds, 10., Paint::Solid(t.accent_soft.fade(k)));
    item.draw(&mut d.ui, bounds.inset_xy(8., 0.), t.ink, compact, l, 17.);
    if hit.hovered {
        let text = match item {
            Item::Power(b) => power_text(b, l),
            Item::Cellular(r) => radio_text(r, l),
            _ => return,
        };
        d.ui.show_tooltip(&text, bounds);
    }
    if hit.clicked {
        d.calendar = false;
        d.center_open = false;
        if matches!(item, Item::Cellular(r) if r.call.is_some()) {
            d.open(AppKind::Phone, None);
            return;
        }
        d.open(
            AppKind::Settings,
            Some(if action == 5 { "network" } else { "display" }),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absent_hardware_takes_no_space_and_small_screens_leave_room_for_notices() {
        let indicators = [0, 1, 2, 3];
        let empty = Strip::new(320., &indicators, Devices::default(), false);
        assert_eq!(empty.width, 22.);
        let power = Battery::from_cbc("1,100,4000", true);
        for w in [280., 320., 360., 390., 414., 480., 600.] {
            let data = Devices {
                battery: power,
                sensors: None,
                sensor_stamp: None,
                vibrator: None,
                radio: Some(Radio {
                    sim: Sim::Ready,
                    registration: Registration::Roaming,
                    access: orbita_mobile::Access::Lte,
                    ..Default::default()
                }),
            };
            let strip = Strip::new(w, &indicators, data, true);
            assert!(strip.frame(Rect::new(0., 0., w, 50.)).x > 160.);
            assert!(strip.width > 90.);
            let hidden = Strip::new(w, &[1], data, false);
            assert_eq!(hidden.width, 0.);
        }
    }
}

impl Desktop {
    pub(super) fn mobile_action(&mut self, action: orbita_mobile::Action) -> bool {
        if !self.stats.devices.radio.is_some_and(|r| action.allowed(r)) {
            return false;
        }
        let ok = self
            .sys
            .mobile_action((self.stats.uptime * 1000.) as u64, action);
        if ok {
            if let Some(r) = self.stats.devices.radio.as_mut() {
                r.busy = true
            }
            self.ui.anims.mark_active();
        }
        ok
    }

    pub(super) fn device_command(&mut self, owner: Option<u64>, line: &str) {
        if let Some(args) = line.strip_prefix("sensors")
            && (args.is_empty() || args.starts_with(' ')) {
            self.sensor_command(owner, args);
            return;
        }
        use orbita_mobile::{Action, Number};
        let data = self.stats.devices;
        let words: Vec<_> = line.split_ascii_whitespace().collect();
        let result = match words.as_slice() {
            ["battery"] => Ok(data.battery.map_or_else(
                || "battery absent".into(),
                |b| {
                    let mut out =
                        format!("battery {}% {:?} {:?}", b.percent, b.direction, b.source);
                    if let Some(v) = b.millivolts {
                        out.push_str(&format!(" {v} mV"));
                    }
                    if let Some(v) = b.capacity_mah {
                        out.push_str(&format!(" {v} mAh"));
                    }
                    out
                },
            )),
            ["sim"] => Ok(data.radio.map_or_else(
                || "modem absent".into(),
                |r| {
                    format!(
                        "SIM {:?} · {:?} · {}{}",
                        r.sim,
                        r.registration,
                        radio_text(r, self.settings.language),
                        if r.simulated { " · simulated" } else { "" }
                    )
                },
            )),
            ["airplane"] => data
                .radio
                .map(|r| format!("airplane {}", if r.airplane { "on" } else { "off" }))
                .ok_or("modem absent"),
            ["call"] | ["call", "status"] => data
                .radio
                .map(|r| match r.call {
                    Some(c) => format!(
                        "call {:?} {}",
                        c.phase,
                        if c.incoming { "incoming" } else { "outgoing" }
                    ),
                    None => "call idle".into(),
                })
                .ok_or("modem absent"),
            _ => {
                let op = match words.as_slice() {
                    ["airplane", value @ ("on" | "off")] => Some(Action::Airplane(*value == "on")),
                    ["call", "dial", parts @ ..] if !parts.is_empty() => {
                        Number::parse(&parts.join(" ")).map(Action::Dial)
                    }
                    ["call", "tone", key] if key.len() == 1 => key
                        .chars()
                        .next()
                        .and_then(orbita_mobile::Tone::new)
                        .map(Action::Tone),
                    ["call", "answer"] => Some(Action::Answer),
                    ["call", "hangup"] => Some(Action::HangUp),
                    _ => None,
                };
                match op {
                    Some(action) if self.mobile_action(action) => Ok("queued".into()),
                    Some(_) => Err("modem unavailable, busy or incompatible call state"),
                    None => Err(
                        "battery | sim | airplane [on|off] | call [status|dial NUMBER|answer|tone KEY|hangup]",
                    ),
                }
            }
        };
        if let Some(w) = self
            .windows
            .iter_mut()
            .find(|w| Some(win_key(w.id, 0)) == owner)
            && let App::Terminal(t) = &mut w.app
        {
            let ok = result.is_ok();
            t.command_result(result.unwrap_or_else(Into::into), ok);
        }
    }
}
