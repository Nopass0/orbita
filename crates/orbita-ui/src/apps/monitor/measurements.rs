//! Sensor UI. Unknown values have no numeric fallback. All units match the
//! checked transport and the fix remains local to this explicitly opened page.
use super::*;
use crate::{anim::Ease, ui::id2};
use orbita_mobile::sensors::{Orientation, Snapshot};

fn scaled(n: i32) -> String {
    let sign = if n < 0 { "−" } else { "" };
    let v = n.unsigned_abs();
    format!("{sign}{}.{}", v / 10, v % 10)
}

fn axis(v: [i16; 3], decimals: bool) -> String {
    let [x, y, z] = v;
    if decimals {
        format!(
            "{}  {}  {}",
            scaled(x.into()),
            scaled(y.into()),
            scaled(z.into())
        )
    } else {
        format!("{x}  {y}  {z}")
    }
}

pub(super) fn reading(cx: &AppCx, i: usize, s: Snapshot) -> (&'static str, String) {
    let l = cx.settings.language;
    let (name, value) = match i {
        0 => (
            l.text("Освещённость", "Ambient light"),
            s.lux.map(|v| format!("{v} {}", l.text("лк", "lx"))),
        ),
        1 => (
            l.text("Расстояние", "Distance"),
            s.distance_mm.map(|v| format!("{v} {}", l.text("мм", "mm"))),
        ),
        2 => (
            l.text("Ускорение · mg", "Acceleration · mg"),
            s.acceleration.map(|v| axis(v, false)),
        ),
        3 => (
            l.text("Гироскоп · °/с", "Gyro · °/s"),
            s.gyro.map(|v| axis(v, true)),
        ),
        4 => (
            l.text("Поле · мкТл", "Magnetic · µT"),
            s.magnetic.map(|v| axis(v, true)),
        ),
        5 => (
            l.text("Температура", "Temperature"),
            s.temperature.map(|v| format!("{} °C", scaled(v.into()))),
        ),
        6 => (
            l.text("Давление", "Pressure"),
            s.pressure
                .map(|v| format!("{}.{:02} {}", v / 100, v % 100, l.text("гПа", "hPa"))),
        ),
        7 => (
            l.text("Влажность", "Humidity"),
            s.humidity.map(|v| format!("{}%", scaled(v.into()))),
        ),
        8 => (l.text("Шаги", "Steps"), s.steps.map(|v| format!("{v}"))),
        _ => (
            l.text("Положение", "Location"),
            s.position.map(|p| {
                format!(
                    "{:.6}°  {:.6}°  {} {}",
                    f64::from(p.north) * 0.000001,
                    f64::from(p.east) * 0.000001,
                    scaled(p.altitude_dm),
                    l.text("м", "m")
                )
            }),
        ),
    };
    (name, value.unwrap_or_else(|| "—".into()))
}

pub(super) fn options(cx: &mut AppCx, d: Design, r: Rect) {
    let t = cx.ui.theme;
    let l = cx.settings.language;
    let p = cx.ui.sensors.preferences;
    let inset = d.inset.min(0.06 * r.w);
    let tight = r.w < 290.;
    let labels = [
        l.text("Автояркость", "Auto-brightness"),
        l.text("Автоповорот", "Auto-rotate"),
        l.text("Экран при звонке", "Call proximity"),
    ];
    let commands = [
        ["sensors light manual", "sensors light auto"],
        ["sensors rotation lock", "sensors rotation auto"],
        ["sensors proximity off", "sensors proximity on"],
    ];
    for (pos, i) in d.options.iter().enumerate() {
        let row = Rect::new(
            r.x + inset,
            r.y + 4. + pos as f32 * d.row,
            r.w - inset * 2.,
            d.row,
        );
        if pos > 0 {
            cx.ui.p.rect(
                Rect::new(row.x, row.y, row.w, 1.),
                0.,
                Paint::Solid(t.ink.percent(0.08)),
            );
        }
        let mut on = [p.automatic, p.rotate, p.proximity][i];
        let switch = Rect::new(row.right() - 50., row.center().y - 14., 50., 28.);
        let pad = if tight { 0. } else { 34. };
        if !tight {
            let (glyph, shade) = [
                (Icon::ISun, 0xf39918),
                (Icon::IRotate, 0x4473ea),
                (Icon::IPhone, 0x18ad66),
            ][i];
            let badge = Rect::new(row.x, row.center().y - 13., 26., 26.);
            cx.ui.p.rect(badge, 7., Paint::Solid(Color::rgb_hex(shade)));
            cx.ui.icon(glyph, badge.inset(4.), Color::WHITE);
        }
        let label = Rect::new(
            row.x + pad,
            row.y,
            (switch.x - 10. - row.x - pad).max(1.),
            row.h,
        );
        let text = if i == 2 && tight {
            l.text("При звонке", "On call")
        } else {
            labels[i]
        };
        cx.ui.p.text_in(label, &text::LABEL_MD, text, t.ink, 0.);
        let k = id2(cx.id("sensor-switch"), i as u64);
        let changed = cx.ui.toggle(k, switch, &mut on).clicked;
        if changed {
            cx.requests
                .push(Request::Devices(None, commands[i][on as usize].into()));
        }
    }
}

pub(super) fn level(cx: &mut AppCx, d: Design, r: Rect, sensor: Option<Snapshot>) {
    let l = cx.settings.language;
    let t = cx.ui.theme;
    let pad = d.inset.min(r.w * 0.08);
    let a = r.inset_xy(pad, 10.);
    let Some(s) = sensor else {
        let title = l.text("Нет данных с датчиков", "No sensor readings");
        let hint = l.text(
            "В виртуальной машине включите --sensors",
            "Start the VM with --sensors",
        );
        let mid = a.center();
        cx.ui.icon(
            Icon::ICompass,
            Rect::new(mid.x - 17., mid.y - 51., 34., 34.),
            t.ink_muted,
        );
        cx.ui.p.text_in(
            Rect::new(a.x, mid.y - 14., a.w, 29.),
            &text::TITLE_MD,
            title,
            t.ink,
            0.5,
        );
        cx.ui.p.text_in(
            Rect::new(a.x, mid.y + 18., a.w, 26.),
            &text::BODY_SM,
            hint,
            t.ink_muted,
            0.5,
        );
        return;
    };
    let size = d.level.min(a.h - 4.).min(a.w * 0.422);
    let has_level = size >= 58. && s.acceleration.is_some();
    let w = if has_level { a.w - size - 8. } else { a.w };
    let name = match cx.ui.sensors.orientation {
        _ if s.acceleration.is_none() => l.text("Подключено", "Connected"),
        Orientation::Portrait => l.text("Вертикально", "Portrait"),
        Orientation::Inverted => l.text("Вверх дном", "Inverted"),
        Orientation::RightUp => l.text("Правый край", "Right edge up"),
        Orientation::LeftUp => l.text("Левый край", "Left edge up"),
    };
    let center = a.center().y;
    let title = if w > 178. {
        text::TITLE_LG
    } else {
        text::TITLE_MD
    };
    let axis = s
        .acceleration
        .map(|v| axis(v, false))
        .unwrap_or_else(|| "—".into());
    let label = l.text("Ускорение · mg", "Acceleration · mg");
    let p = &mut cx.ui.p;
    p.text_in(
        Rect::new(a.x, center - 51., w, 34.),
        &title,
        name,
        t.ink,
        0.,
    );
    p.text_in(
        Rect::new(a.x, center - 6., w, 22.),
        &text::BODY_SM,
        label,
        t.ink_muted,
        0.,
    );
    p.text_in(
        Rect::new(a.x, center + 17., w, 23.),
        &text::MONO_SM,
        &axis,
        t.ink,
        0.,
    );
    if let (true, Some([x, y, _])) = (has_level, s.acceleration) {
        let anchor = Vec2::new(a.right() - size * 0.5, center);
        let k = cx.id("level");
        let signal = d.signal.color(t);
        let ui = &mut cx.ui;
        let circle = |rad: f32| Rect::new(anchor.x - rad, anchor.y - rad, rad * 2., rad * 2.);
        let r = size * 0.5;
        ui.p.rect(circle(r), r, Paint::Solid(signal.percent(0.07)));
        ui.p.stroke_rect(circle(r), r, 1.2, signal.percent(0.34));
        ui.p.stroke_rect(circle(r * 0.5), r * 0.5, 1., signal.percent(0.24));
        for b in [
            Rect::new(anchor.x - r, anchor.y - 0.5, size, 1.),
            Rect::new(anchor.x - 0.5, anchor.y - r, 1., size),
        ] {
            ui.p.rect(b, 0., Paint::Solid(signal.percent(0.22)));
        }
        let (dx, dy) = unit(x, y);
        let motion = if d.tilt { 0.146 } else { 0. };
        let x = ui.anim(id2(k, 1), dx, motion, Ease::Out);
        let y = ui.anim(id2(k, 2), dy, motion, Ease::Out);
        let px = anchor.x + x * r * 0.72;
        let py = anchor.y - y * r * 0.72;
        let radius = size * 0.089;
        let b = Rect::new(px - radius, py - radius, radius * 2., radius * 2.);
        ui.p.rect(b, radius, Paint::Solid(signal));
        ui.p.stroke_rect(b, radius, 1., Color::WHITE.percent(0.58));
    }
}

fn unit(x: i16, y: i16) -> (f32, f32) {
    let (x, y) = (x as f32 * 0.001, y as f32 * 0.001);
    let norm = crate::math::sqrt(x * x + y * y).max(1.);
    (x / norm, y / norm)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn negative_values_keep_the_sign_and_high_acceleration_cannot_leave_the_dial() {
        assert_eq!(scaled(-4), "−0.4");
        assert_eq!(axis([0, -1000, 0], false), "0  -1000  0");
        for (x, y) in [(0, 0), (1000, 0), (1000, -1000), (-16000, 16000)] {
            let (a, b) = unit(x, y);
            assert!(a * a + b * b <= 1.0001);
        }
    }
}
