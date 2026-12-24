//! One shared master for the Control Center and Settings. Unsupported PCM
//! controls are omitted when the only device is the PIT speaker.
use super::*;
use crate::{
    anim::Ease,
    apps::{AppKind, draw_app_icon},
    shell::sound::Source,
    tokens::TextStyle,
};

pub(super) fn height(width: f32, pcm: bool) -> f32 {
    if !pcm {
        230.
    } else if width < 455. {
        812.
    } else {
        490.
    }
}

pub(super) fn page(cx: &mut AppCx, area: Rect) {
    let t = cx.ui.theme;
    let lang = cx.settings.language;
    let header = Rect::new(area.x, area.y, area.w, 32.);
    cx.ui.p.text_in(
        header,
        &text::TITLE_LG,
        cx.ui.locale.section("sound", Section::Sound.title(lang)),
        t.ink,
        0.,
    );
    cx.ui.p.text_in(
        header,
        &text::MONO_SM,
        cx.settings.mixer.device(lang),
        t.ink_muted,
        1.,
    );
    if !cx.settings.mixer.available() {
        let narrow = area.w < 455.;
        let master = Rect::new(area.x, area.y + 44., area.w, if narrow { 96. } else { 52. });
        group(cx.ui, master);
        channel(cx, master, None, narrow);
        for (i, line) in [
            lang.text(
                "Громкость сохранится в профиле.",
                "Volume is saved in your profile.",
            ),
            lang.text(
                "Для вывода нужен VirtIO Sound.",
                "Connect VirtIO Sound for playback.",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let font = &text::BODY_SM;
            let fit = cx.ui.p.ellipsize(font, line, area.w);
            cx.ui.p.text_in(
                Rect::new(area.x, master.bottom() + 12. + i as f32 * 22., area.w, 22.),
                font,
                &fit,
                t.ink_muted,
                0.,
            );
        }
        return;
    }
    if !cx.settings.mixer.pcm {
        let card = Rect::new(area.x, area.y + 46., area.w, 72.);
        group(cx.ui, card);
        row_label(
            cx.ui,
            card,
            card.y + 4.,
            lang.text("Системные звуки", "System sounds"),
            None,
        );
        let mut on = cx.settings.output_enabled();
        if cx
            .ui
            .toggle(
                cx.id("pit"),
                Rect::new(card.right() - 60., card.y + 23., 44., 26.),
                &mut on,
            )
            .clicked
        {
            cx.settings.set_output_enabled(on);
        }
        for (i, line) in [
            lang.text(
                "Динамик поддерживает только сигналы.",
                "The PC speaker supports cues only.",
            ),
            lang.text(
                "Для микшера подключите AC’97.",
                "Attach AC’97 for PCM mixing.",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            cx.ui.p.text_in(
                Rect::new(area.x, card.bottom() + 12. + i as f32 * 22., area.w, 22.),
                &text::BODY_SM,
                line,
                t.ink_muted,
                0.,
            );
        }
        return;
    }
    let narrow = area.w < 455.;
    let pitch = if narrow { 96. } else { 52. };
    let master = Rect::new(area.x, area.y + 44., area.w, pitch);
    let design = cx.ui.settings_design;
    if design.meter_height > 0. {
        cx.settings.mixer.monitor();
        if cx.settings.mixer.streams(None) > 0 {
            cx.ui.anims.mark_active();
        }
    }
    if design.mixer_glass {
        let fill = t.surface_raised.mix(t.accent_soft, 0.22).fade(0.70);
        cx.ui.p.fresh_lenses();
        cx.ui.lens(master, design.radius, fill);
    } else {
        group(cx.ui, master);
    }
    channel(cx, master, None, narrow);
    let card = Rect::new(
        area.x,
        master.bottom() + 44.,
        area.w,
        pitch * Source::ALL.len() as f32,
    );
    cx.ui.p.text_in(
        Rect::new(area.x + 2., master.bottom() + 10., area.w, 24.),
        &text::LABEL_MD,
        lang.text("Микшер приложений", "App mixer"),
        t.ink_muted,
        0.,
    );
    group(cx.ui, card);
    for (i, source) in Source::ALL.into_iter().enumerate() {
        let row = Rect::new(card.x, card.y + i as f32 * pitch, card.w, pitch);
        if i != 0 {
            divider(cx.ui, card, row.y);
        }
        channel(cx, row, Some(source), narrow);
    }
    cx.ui.p.text_in(
        Rect::new(area.x + 2., card.bottom() + 9., (area.w - 70.).max(0.), 24.),
        &text::BODY_SM,
        lang.text(
            "Системные звуки и сигналы приложений",
            "System and application cues",
        ),
        t.ink_muted,
        0.,
    );
    let r = Rect::new(area.right() - 58., card.bottom() + 9., 44., 26.);
    cx.ui.toggle(cx.id("sounds"), r, &mut cx.settings.sounds);
}

fn channel(cx: &mut AppCx, row: Rect, source: Option<Source>, narrow: bool) {
    let t = cx.ui.theme;
    let lang = cx.settings.language;
    let mixer = cx.settings.mixer;
    let key = id2(cx.id("mix"), source.map_or(0, |s| s as u64 + 1));
    let channel = source.unwrap_or(Source::System);
    let raw = mixer.levels[channel as usize];
    let master = source.is_none();
    let mut on = if master { !mixer.muted } else { raw & 128 == 0 };
    let mut fraction = if master {
        cx.settings.volume
    } else {
        (raw & 127) as f32 / 100.
    };
    let name = if master {
        lang.text("Общая", "Master")
    } else {
        channel.title(lang)
    };
    let y = row.y + if narrow { 23. } else { 26. };
    let label = Rect::new(
        row.x + 13.,
        y - 21.,
        if narrow { (row.w - 170.).max(0.) } else { 111. },
        42.,
    );
    let control = Rect::new(row.right() - 62., y - 13., 44., 26.);
    let button = Rect::new(row.right() - 155., y - 14., 78., 28.);
    let bar = if narrow {
        Rect::new(row.x + 20., row.y + 56., (row.w - 98.).max(1.), 20.)
    } else {
        Rect::new(row.x + 132., y - 10., row.w - 360., 20.)
    };
    let meter = Rect::new(bar.right() + 8., bar.y - 4., 54., 28.);
    let live = mixer.streams(source);
    let show_icon = cx.ui.settings_design.mixer_icons && label.w >= 97.;
    let label = if show_icon {
        let (slot, text) = label.split_left(32.);
        let icon = slot.split_left(25.).0.center_box(25., 25.);
        let app = match source {
            Some(Source::Editor) => Some(AppKind::Editor),
            Some(Source::Terminal) => Some(AppKind::Terminal),
            Some(Source::Browser) => Some(AppKind::Browser),
            Some(Source::Video) => Some(AppKind::Video),
            Some(Source::Files) => Some(AppKind::Files),
            _ => None,
        };
        if let Some(kind) = app {
            draw_app_icon(cx.ui, kind, icon, false);
        } else {
            let icon_id = if master {
                if on { Icon::IVolume } else { Icon::IMute }
            } else {
                Icon::IBell
            };
            cx.ui.icon_w(icon_id, icon.inset(1.), t.accent_text, 1.3);
        }
        text
    } else {
        label
    };
    let title = if live == 0 {
        label
    } else {
        label.split_top(23.).0
    };
    let font = if label.w >= 88. {
        &text::LABEL_MD
    } else {
        &text::LABEL_13
    };
    let name = cx.ui.p.ellipsize(font, name, label.w);
    cx.ui
        .p
        .text_in(title, font, &name, if on { t.ink } else { t.ink_muted }, 0.);
    if live > 0 {
        let audible = on && fraction > 0. && cx.settings.output_enabled();
        let info = if !audible {
            lang.text("Без звука", "Muted").into()
        } else if master || live > 1 {
            let unit = match (live % 100, live % 10) {
                (11..=14, _) => "потоков",
                (_, 1) => "поток",
                (_, 2..=4) => "потока",
                _ => "потоков",
            };
            format!(
                "{live} {}",
                lang.text(unit, if live == 1 { "stream" } else { "streams" })
            )
        } else {
            lang.text("Играет", "Playing").into()
        };
        let sub = TextStyle {
            size: 11.,
            line: 14.,
            ..text::LABEL_SM
        };
        let row = label.split_bottom(19.).1;
        let (dot, left) = row.split_left(11.);
        let color = if audible { t.accent_text } else { t.ink_muted };
        cx.ui
            .p
            .rect(dot.center_box(6., 6.), 3., Paint::Solid(color));
        let info = cx.ui.p.ellipsize(&sub, &info, left.w);
        cx.ui.p.text_in(left, &sub, &info, color, 0.);
    }
    if cx.ui.slider(id2(key, 1), bar, &mut fraction) {
        on = true;
    }
    let h = cx.ui.settings_design.meter_height;
    if h > 0. {
        let peak = f32::from(mixer.peak(source)) / 32_768.;
        // A square-root scale keeps quiet speech legible. The source
        // measurement is linear, after individual and master attenuation.
        let level = cx.ui.anim(id2(key, 4), libm::sqrtf(peak), 0.12, Ease::Out);
        if level > 0.001 || live > 0 {
            let rail = Rect::new(bar.x, bar.bottom() + 3., bar.w, h);
            cx.ui.p.rect(rail, h / 2., Paint::Solid(t.ink.fade(0.09)));
            if level > 0.001 {
                let width = (bar.w * level).min(bar.w);
                let fill = if peak >= 0.999 { t.danger } else { t.accent };
                cx.ui.p.rect(
                    rail.split_left(width).0,
                    h / 2.,
                    Paint::linear(90., t.success, fill),
                );
            }
        }
    }
    let percent = libm::roundf(fraction * 100.) as u8;
    cx.ui.p.text_in(
        meter,
        &text::MONO_SM,
        &format!("{percent}%"),
        t.ink_muted,
        1.,
    );
    cx.ui.toggle(id2(key, 2), control, &mut on);
    if master {
        cx.settings.mixer.muted = !on;
        cx.settings.volume = fraction;
    } else {
        cx.settings.mixer.levels[channel as usize] = percent | (u8::from(!on) << 7);
    }
    if !mixer.available() {
        return;
    }
    let active = !master && mixer.playing & (1 << channel as usize) != 0;
    let caption = if active {
        lang.text("Стоп", "Stop")
    } else {
        lang.text("Тест", "Test")
    };
    if cx
        .ui
        .button(
            id2(key, 3),
            button,
            caption,
            ButtonKind::Neutral,
            ButtonSize::Sm,
            None,
        )
        .clicked
    {
        if active {
            cx.requests.push(Request::Play(channel, None));
        } else {
            cx.settings.mixer.test(channel);
        }
    }
}
