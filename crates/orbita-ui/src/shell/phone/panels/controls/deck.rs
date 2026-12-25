//! Portrait controls. Keep the two gauges next to each other and reserve the
//! full bottom edge for dismissal even with every optional action enabled.
use super::*;

#[derive(Debug)]
struct Layout {
    top: Rect,
    tools: Rect,
    levels: Rect,
    extra: Rect,
    footer: Rect,
    gap: f32,
}

impl Layout {
    fn new(area: Rect, gap: f32, count: usize, buttons: usize) -> Self {
        let rows = count.saturating_sub(5).div_ceil(4);
        let units = 4 + rows + usize::from(buttons > 0);
        let gap = gap.min(area.h / (units as f32 * 6.)).clamp(5., 18.);
        let unit = ((area.w - 3. * gap) / 4.)
            .min(104.)
            .min((area.h + gap) / units as f32 - gap);
        let block = 2. * unit + gap;
        let head = block.min(212.);
        let free = (area.h + gap - units as f32 * (unit + gap)).max(0.);
        let lead = (free * 0.025).min(7.);
        let space = gap + (free * 0.05).min(12.);
        let top = Rect::new(area.x, area.y + lead, area.w, head);
        let half = (area.w - gap) * 0.5;
        let tools = Rect::new(area.x, top.bottom() + space, half, block);
        let levels = Rect::new(tools.right() + gap, tools.y, half, block);
        let extra = Rect::new(
            area.x,
            tools.bottom() + space,
            area.w,
            ((unit + gap) * rows as f32 - gap).max(0.),
        );
        let foot_y = if rows == 0 {
            extra.y
        } else {
            extra.bottom() + space
        };
        let footer = Rect::new(area.x, foot_y, area.w, if buttons == 0 { 0. } else { unit });
        Self {
            top,
            tools,
            levels,
            extra,
            footer,
            gap,
        }
    }
}

pub(super) fn show(d: &mut Desktop, area: Rect, gap: f32, actions: &[usize]) {
    let l = Layout::new(area, gap, actions.len(), d.skin.phone_buttons.len());
    let n = actions.len().min(2);
    for (i, &a) in actions.iter().take(n).enumerate() {
        toggle(d, a, Grid::cell(l.top, l.gap, n, i), true);
    }
    let h = (l.tools.h - l.gap) * 0.5;
    let first = Rect::new(l.tools.x, l.tools.y, l.tools.w, h);
    for (i, &a) in actions.iter().skip(2).take(2).enumerate() {
        toggle(d, a, Grid::cell(first, l.gap, 2, i), false);
    }
    if let Some(&a) = actions.get(4) {
        toggle(d, a, first.translate(Vec2::new(0., h + l.gap)), false);
    }
    for i in 0..d.skin.levels.len() {
        let r = Grid::cell(l.levels, l.gap, d.skin.levels.len(), i);
        level(d, r.center_box(r.w.min(111.), r.h), d.skin.levels[i] == 1);
    }
    for (i, &a) in actions.iter().skip(5).enumerate() {
        let row = Rect::new(
            l.extra.x,
            l.extra.y + (i / 4) as f32 * (h + l.gap),
            l.extra.w,
            h,
        );
        toggle(d, a, Grid::cell(row, l.gap, 4, i % 4), false);
    }
    auxiliary(d, l.footer, l.gap);
}

pub(super) fn compact(
    ui: &mut Ui,
    r: Rect,
    press: f32,
    k: f32,
    opacity: f32,
    tint: Color,
    icon: Icon,
    title: &str,
    sub: &str,
    _action: usize,
) {
    let side = r.w.min(r.h).min(91.);
    let circle = r.center_box(side, side);
    ui.p.push_transform(r.center(), 1. - 0.09 * press, Vec2::ZERO);
    material::surface(ui, circle, side / 2., opacity, tint, k, press);
    let size = (side * 0.38).clamp(20., 35.);
    let ink = ui.theme.ink.mix(tint.mix(ui.theme.ink, 0.18), k);
    ui.icon_w(icon, circle.center_box(size, size), ink, 1.18);
    ui.p.pop_transform();
    if r.contains(ui.mouse) && !ui.touch {
        ui.show_tooltip(&format!("{title} · {sub}"), r);
    }
}

pub(super) fn radios(d: &mut Desktop, r: Rect) {
    let radio = d.stats.devices.radio;
    let airplane = radio.is_some_and(|a| a.airplane);
    let cellular = radio.is_some_and(|a| a.online());
    let peer = d.sys.nearby().map(|l| l.status());
    let nearby = peer.as_ref().is_some_and(|s| s.online);
    let bluetooth = nearby
        && !airplane
        && peer.is_some_and(|s| s.mode == Some(orbita_mobile::nearby::Mode::Bluetooth));
    let t = d.ui.theme;
    let lang = d.settings.language;
    let reveal = Reveal::begin(
        &mut d.ui,
        d.phone.as_ref(),
        d.skin.style.phone_panel_flow,
        r,
    );
    let ui = &mut d.ui;
    material::surface(
        ui,
        r,
        d.skin.style.phone_control_radius.min(r.h * 0.35),
        d.skin.style.phone_control_opacity,
        t.accent,
        0.,
        0.,
    );
    let pad = (r.w.min(r.h) * 0.064).clamp(6., 15.);
    let region = r.inset_xy(pad, pad);
    let mut clicked = None;
    for (i, (icon, label, on, color)) in [
        (
            Icon::IPlane,
            lang.text("Авиарежим", "Airplane"),
            airplane,
            0xf28b1d,
        ),
        (
            Icon::ISignal,
            lang.text("Сотовая связь", "Cellular"),
            cellular,
            0x1eac64,
        ),
        (Icon::IWifi, "Wi-Fi", false, 0x127cff),
        (Icon::ILink, "Bluetooth", bluetooth, 0x1578fa),
    ]
    .into_iter()
    .enumerate()
    {
        let h = region.h * 0.5;
        let row = Rect::new(region.x, region.y + (i / 2) as f32 * h, region.w, h);
        let cell = Grid::cell(row, 0., 2, i % 2);
        let key = id2(id("quick-radio"), i as u64);
        let hit = ui.interact(key, cell);
        let press = ui.hover_t(key, hit.down);
        let k = ui.anim(
            id2(key, 1),
            if on { 1. } else { 0. },
            motion::BASE,
            Ease::Soft,
        );
        let size = cell.w.min(cell.h) * 0.84 * (1. - 0.09 * press);
        let b = cell.center_box(size, size);
        ui.p.rect(
            b,
            size / 2.,
            Paint::Solid(
                t.ink
                    .fade(0.125 + 0.11 * press)
                    .mix(Color::rgb_hex(color), k),
            ),
        );
        let g = b.center_box(size * 0.51, size * 0.51);
        let ink = t.ink.mix(Color::WHITE, k);
        if i == 3 {
            let p = |x: f32, y: f32| Vec2::new(g.x + g.w * x, g.y + g.h * y);
            let path = [
                p(0.2, 0.22),
                p(0.78, 0.75),
                p(0.49, 0.98),
                p(0.49, 0.02),
                p(0.78, 0.25),
                p(0.2, 0.78),
            ];
            ui.p.polyline(
                &path,
                false,
                (size * 0.052).max(1.5),
                0.75,
                Paint::Solid(ink),
                b,
            );
        } else {
            ui.icon_w(icon, g, ink, 1.14);
        }
        if hit.hovered {
            ui.show_tooltip(label, cell);
        }
        if hit.clicked {
            clicked = Some(i);
        }
    }
    reveal.end(ui);
    match clicked {
        Some(0) if radio.is_some() => {
            if !radio.unwrap().busy {
                d.mobile_action(orbita_mobile::Action::Airplane(!airplane));
            }
        }
        Some(3) if nearby => {
            d.center_open = false;
            d.show_sharing(None);
        }
        Some(_) => {
            d.center_open = false;
            d.open(AppKind::Settings, Some("network"));
        }
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_free_layout_keeps_the_level_tracks_short_and_reachable() {
        for (w, h) in [
            (282., 426.),
            (323., 573.),
            (360., 690.),
            (434., 856.),
            (564., 900.),
        ] {
            for count in 1..=orbita_abi::shell_actions::PHONE_CONTROLS.len() {
                for gap in [6., 14., 22.] {
                    let area = Rect::new(14., 120., w, h);
                    let l = Layout::new(area, gap, count, 4);
                    assert!(l.top.bottom() < l.tools.y);
                    assert!(l.tools.right() < l.levels.x);
                    assert!(l.levels.h >= 90. && l.levels.h <= 228.);
                    assert!(l.levels.bottom() < l.footer.y);
                    assert!(
                        l.footer.h >= 44. && l.footer.bottom() <= area.bottom() + 0.02,
                        "{l:?}"
                    );
                    if count > 5 {
                        assert!(l.extra.y > l.levels.bottom() && l.extra.bottom() < l.footer.y);
                    }
                }
            }
        }
    }
}
