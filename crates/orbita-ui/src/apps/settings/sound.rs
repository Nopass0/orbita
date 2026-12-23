//! One shared master for the Control Center and Settings. Unsupported PCM
//! controls are omitted when the only device is the PIT speaker.
use super::*;
use crate::shell::sound::Source;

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
    group(cx.ui, master);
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
        row.x + 16.,
        y - 14.,
        if narrow { (row.w - 174.).max(0.) } else { 110. },
        28.,
    );
    let control = Rect::new(row.right() - 62., y - 13., 44., 26.);
    let button = Rect::new(row.right() - 155., y - 14., 78., 28.);
    let bar = if narrow {
        Rect::new(row.x + 20., row.y + 56., (row.w - 98.).max(1.), 20.)
    } else {
        Rect::new(row.x + 132., y - 10., row.w - 360., 20.)
    };
    let meter = Rect::new(bar.right() + 8., bar.y - 4., 54., 28.);
    cx.ui.p.text_in(
        label,
        &text::LABEL_MD,
        name,
        if on { t.ink } else { t.ink_muted },
        0.,
    );
    if cx.ui.slider(id2(key, 1), bar, &mut fraction) {
        on = true;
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
