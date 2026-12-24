//! A cue owns text only. Layout and menus are native and shared by
//! local files and video elements, with the same contrast and motion rules.
use super::Track;
use crate::{
    Color,
    geom::{Rect, Vec2},
    gfx::{Paint, Painter, Shadow},
    tokens::{TextStyle, text},
    ui::{MenuItem, Ui},
};
use alloc::{format, string::String, vec::Vec};
use orbita_abi::appearance::Language;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(in crate::apps) enum SubtitleStyle {
    #[default]
    Standard,
    Large,
    Contrast,
    Compact,
}

const STYLES: [SubtitleStyle; 4] = [
    SubtitleStyle::Standard,
    SubtitleStyle::Large,
    SubtitleStyle::Contrast,
    SubtitleStyle::Compact,
];

impl SubtitleStyle {
    fn name(self, lang: Language) -> &'static str {
        match self {
            Self::Standard => lang.text("По теме", "Use theme"),
            Self::Large => lang.text("Крупный текст", "Larger text"),
            Self::Contrast => lang.text("Высокий контраст", "High contrast"),
            Self::Compact => lang.text("Компактные", "Compact"),
        }
    }
}

pub(in crate::apps) fn language_label(code: &str, lang: Language) -> String {
    let (base, region) = code.split_once('-').unwrap_or((code, ""));
    let label = match base {
        "" => lang.text("Основная", "Default"),
        "ru" | "rus" => "Русский",
        "en" | "eng" => "English",
        "uk" | "ukr" => "Українська",
        "be" | "bel" => "Беларуская",
        "kk" | "kaz" => "Қазақша",
        "es" | "spa" => "Español",
        "fr" | "fra" => "Français",
        "de" | "deu" => "Deutsch",
        "it" | "ita" => "Italiano",
        "pt" | "por" => "Português",
        "pl" | "pol" => "Polski",
        "tr" | "tur" => "Türkçe",
        "zh" | "zho" => lang.text("Китайский", "Chinese"),
        "ja" | "jpn" => lang.text("Японский", "Japanese"),
        "ko" | "kor" => lang.text("Корейский", "Korean"),
        "ar" | "ara" => lang.text("Арабский", "Arabic"),
        _ => return code.to_ascii_uppercase(),
    };
    if region.is_empty() {
        label.into()
    } else {
        format!("{label} ({})", region.to_ascii_uppercase())
    }
}

/// Off, one row per available language, separator, then presentation.
#[derive(Debug, PartialEq, Eq)]
pub(in crate::apps) enum CaptionChoice {
    Off,
    Language(usize),
    Style(SubtitleStyle),
}

impl CaptionChoice {
    pub(in crate::apps) fn from_index(row: usize, languages: usize) -> Option<Self> {
        if row == 0 {
            return Some(Self::Off);
        }
        if row <= languages {
            return Some(Self::Language(row - 1));
        }
        let index = row.checked_sub(languages + 2)?;
        STYLES.get(index).copied().map(Self::Style)
    }
}

pub(in crate::apps) fn caption_menu(
    ui: &mut Ui,
    owner: u64,
    rect: Rect,
    labels: Vec<String>,
    selected: Option<usize>,
    style: SubtitleStyle,
    lang: Language,
) {
    let mut items = Vec::with_capacity(labels.len() + 6);
    items.push(
        MenuItem::new(lang.text("Без субтитров", "Captions off"), None).checked(selected.is_none()),
    );
    let width = if ui.touch { 254. } else { 244. };
    for (i, label) in labels.iter().enumerate() {
        let label = ui.p.ellipsize(&text::BODY_MD, label, width - 64.);
        items.push(MenuItem::new(&label, None).checked(selected == Some(i)));
    }
    items.push(MenuItem::sep());
    for choice in STYLES {
        items.push(MenuItem::new(choice.name(lang), None).checked(choice == style));
    }
    ui.open_keyboard_popup(
        owner,
        Vec2::new(rect.right() - width, rect.bottom() + 4.),
        width,
        items,
    );
}

// One bounded search per line. Do not allocate a run for every byte of
// an unbroken subtitle or recompute all prefixes of a 1024-byte caption.
fn split<'a>(p: &Painter, style: &TextStyle, value: &'a str, width: f32) -> (&'a str, &'a str) {
    let (line, rest) = value.split_once('\n').unwrap_or((value, ""));
    if p.measure(style, line) <= width {
        return (line, rest.trim_start());
    }
    let mut lo = line.chars().next().map_or(0, char::len_utf8);
    let mut hi = line.len();
    while lo < hi {
        let mid = line.ceil_char_boundary((lo + hi).div_ceil(2));
        if p.measure(style, &line[..mid]) <= width {
            lo = mid;
        } else {
            hi = line.floor_char_boundary(mid - 1);
        }
    }
    let end = line[..lo].rfind(' ').filter(|s| *s > 0).unwrap_or(lo);
    (&value[..end], value[end..].trim_start())
}

impl Track {
    pub(in crate::apps) fn paint(
        &self,
        ui: &mut Ui,
        area: Rect,
        seconds: f64,
        style: SubtitleStyle,
    ) {
        self.paint_tinted(ui, area, seconds, style, None);
    }

    pub(in crate::apps::video) fn paint_tinted(
        &self,
        ui: &mut Ui,
        area: Rect,
        seconds: f64,
        style: SubtitleStyle,
        tint: Option<Color>,
    ) {
        let Some(cue) = self.active(seconds) else {
            return;
        };
        if area.w < 74. || area.h < 26. {
            return;
        }
        let d = ui.views.video;
        let scale = match style {
            SubtitleStyle::Large => 1.35,
            SubtitleStyle::Compact => 0.79,
            _ => 1.,
        };
        let size = (d.font * scale)
            .min((area.h / 7.).max(14.) * scale)
            .min((area.h - 8.) / 1.28)
            .clamp(11., 40.);
        let font = TextStyle {
            size,
            line: size * 1.28,
            ..text::LABEL_MD
        };
        let max_lines = (((area.h - 8.) / font.line) as usize).clamp(1, 3);
        let xpad = (size * 0.50).min(12.);
        let bound = (area.w
            * cue
                .place
                .size
                .unwrap_or(d.caption_width)
                .min(d.caption_width))
        .max(58.)
        .min(area.w);
        let max_text = bound - xpad * 2.;
        let mut rows = [""; 3];
        let mut count = 0;
        let mut width = 0f32;
        let mut pending = cue.lines.trim();
        while count < max_lines && !pending.is_empty() {
            let (line, rest) = split(&ui.p, &font, pending, max_text);
            rows[count] = line;
            width = width.max(ui.p.measure(&font, line));
            pending = rest;
            count += 1;
        }
        if count == 0 {
            return;
        }
        let w = (width + xpad * 2.).min(bound);
        let h = font.line * count as f32 + 7.;
        let progress = if d.caption_motion && ui.look.animations {
            let ms = (seconds * 1000.) as f32;
            ((ms - cue.start as f32) / 105.)
                .min((cue.end as f32 - ms) / 82.)
                .clamp(0., 1.)
        } else {
            1.
        };
        let k = progress * (2. - progress);
        let align = cue.place.align.unwrap_or(0.5);
        let x = (area.w * cue.place.position.unwrap_or(align) - w * align).clamp(0., area.w - w);
        let line = match d.caption_position {
            1 => 0.,
            2 => 1.,
            _ => cue.place.line.unwrap_or(1.),
        };
        let y = (area.h - h).max(0.) * line;
        let plate = Rect::new(area.x + x, area.y + y - 2.5 * (1. - k), w, h);
        let tone = if style == SubtitleStyle::Contrast {
            2
        } else {
            d.caption_tone
        };
        let plain = Color::rgb_hex(0x090a0f);
        let (ink, fill) = match tone {
            1 => (Color::WHITE, Color::BLACK),
            2 => (Color::rgb_hex(0xffec74), Color::BLACK),
            3 => (Color::BLACK, Color::WHITE.fade(d.caption_opacity.max(0.8))),
            _ => (
                Color::WHITE,
                match tint {
                    Some(light) => plain.mix(light, 0.30).fade(d.caption_opacity.max(0.8)),
                    None => plain.fade(d.caption_opacity),
                },
            ),
        };
        let corner = d.caption_radius.min(h * 0.5);
        ui.p.push_opacity(if tone == 2 { 1. } else { 0.72 + 0.28 * k });
        if tone == 0 && d.glass {
            if let Some(light) = tint {
                ui.p.shadow(
                    plate,
                    corner,
                    Shadow::new(0., 1., 11., 1., light.fade(0.37)),
                );
            }
            ui.lens(plate, corner, fill);
        } else {
            ui.p.rect(plate, corner, Paint::Solid(fill));
        }
        for (index, line) in rows[..count].iter().enumerate() {
            let text_area = Rect::new(
                plate.x + xpad,
                plate.y + 3.5 + font.line * index as f32,
                w - 2. * xpad,
                font.line,
            );
            ui.p.text_in(text_area, &font, line, ink, align);
        }
        ui.p.pop_opacity();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn line_breaks_progress_over_long_utf8_even_on_a_narrow_player() {
        let p = Painter::new();
        let f = &text::LABEL_MD;
        let s = "Камера ждёт\n接続";
        let (line, rest) = split(&p, f, s, p.measure(f, "Камера жд"));
        assert_eq!(line, "Камера");
        assert_eq!(rest, "ждёт\n接続");
        let mut left = s;
        let mut total = 0;
        while !left.is_empty() {
            let (a, b) = split(&p, f, left, 0.);
            assert_eq!(a.chars().count(), 1);
            assert!(b.len() < left.len());
            left = b;
            total += 1;
        }
        assert_eq!(total, 12);
    }
    #[test]
    fn commands_account_for_separator_and_language_variants() {
        use CaptionChoice::*;
        assert_eq!(CaptionChoice::from_index(0, 2), Some(Off));
        assert_eq!(CaptionChoice::from_index(2, 2), Some(Language(1)));
        assert_eq!(CaptionChoice::from_index(3, 2), None);
        assert_eq!(
            CaptionChoice::from_index(4, 2),
            Some(Style(SubtitleStyle::Standard))
        );
        assert_eq!(CaptionChoice::from_index(8, 2), None);
        assert_eq!(
            language_label("pt-br", orbita_abi::appearance::Language::English),
            "Português (BR)"
        );
    }
}
