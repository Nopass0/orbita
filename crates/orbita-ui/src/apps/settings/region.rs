//! The popup owns one snapshot of offsets and rows. On selection use the
//! exact row identity from that snapshot, including across a clock change.
use super::*;
use crate::{
    shell::timezone::{Region, minute},
    ui::MenuItem,
};
use alloc::{string::String, vec::Vec};

#[derive(Default)]
pub(super) struct Picker {
    query: TextEdit,
    choices: Vec<Option<Region>>,
}

fn offset_label(offset: i16) -> String {
    if offset == 0 {
        return "UTC".into();
    }
    let sign = if offset < 0 { '−' } else { '+' };
    format!("UTC{sign}{:02}:{:02}", offset.abs() / 60, offset.abs() % 60)
}

fn title(location: Option<Region>, lang: Language, instant: Option<u32>, fixed: i16) -> String {
    let Some(zone) = location else {
        return offset_label(fixed);
    };
    let city = zone.label(lang);
    match instant {
        Some(time) => format!("{}  ·  {city}", offset_label(zone.at(time))),
        None => city.into(),
    }
}

impl Picker {
    fn build(
        &mut self,
        lang: Language,
        instant: Option<u32>,
        selected: Option<Region>,
        fixed: i16,
    ) -> Vec<MenuItem> {
        self.choices.clear();
        let query = self.query.text.trim().replace('_', " ").to_lowercase();
        let mut rows = Vec::new();
        if query.is_empty() || "utc".starts_with(&query) {
            self.choices.push(None);
            rows.push(MenuItem::new("UTC", None).checked(selected.is_none() && fixed == 0));
        }
        let mut matches: Vec<_> = Region::all()
            .filter(|zone| {
                query.is_empty()
                    || zone
                        .label(Language::Russian)
                        .to_lowercase()
                        .contains(&query)
                    || zone
                        .name()
                        .replace('_', " ")
                        .to_ascii_lowercase()
                        .contains(&query)
            })
            .map(|zone| (instant.map_or(0, |m| zone.at(m)), zone))
            .collect();
        matches.sort_unstable_by_key(|(offset, zone)| (*offset, zone.label(lang)));
        for (_, location) in matches {
            let region = Some(location);
            self.choices.push(region);
            rows.push(
                MenuItem::new(&title(region, lang, instant, fixed), None)
                    .checked(region == selected),
            );
        }
        if rows.is_empty() {
            let mut message =
                MenuItem::new(lang.text("Регион не найден", "No matching region"), None);
            message.disabled = true;
            rows.push(message);
        }
        rows
    }

    pub(super) fn show(&mut self, cx: &mut AppCx, zone: Rect) {
        let lang = cx.settings.language;
        let instant = cx.sys.clock().and_then(minute);
        group(cx.ui, zone);
        let title_rect = Rect::new(
            zone.x + 16.,
            zone.y + 8.,
            (zone.w * 0.42 - 24.).max(32.),
            42.,
        );
        let label = if zone.w >= 420. {
            lang.text("Часовой пояс", "Time zone")
        } else {
            lang.text("Регион", "Region")
        };
        cx.ui
            .p
            .text_in(title_rect, &text::LABEL_MD, label, cx.ui.theme.ink, 0.);
        let search = Rect::new(
            zone.x + zone.w * 0.42,
            zone.y + 10.,
            zone.w * 0.58 - 14.,
            38.,
        );
        let find = cx.ui.text_field(
            cx.id("city-name"),
            search,
            &mut self.query,
            lang.text("Найти город", "Find city"),
            Some(Icon::ISearch),
        );
        let control = Rect::new(zone.x + 14., zone.y + 58., zone.w - 28., 42.);
        let selected = cx.settings.region;
        let fixed = cx.settings.utc_offset;
        let current = title(selected, lang, instant, fixed);
        if let Some(index) =
            cx.ui
                .select_generated(cx.id("region"), control, &current, find.clicked, |_| {
                    self.build(lang, instant, selected, fixed)
                })
        {
            if let Some(choice) = self.choices.get(index) {
                cx.settings.region = *choice;
                if choice.is_none() {
                    cx.settings.utc_offset = 0;
                }
                self.query.set("");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_in_both_languages_and_keeps_the_identity_of_equal_offsets() {
        let mut picker = Picker::default();
        let current = Region::find("Europe/Moscow");
        let items = picker.build(Language::English, Some(0), current, 0);
        assert_eq!(items.len(), Region::all().len() + 1);
        let index = items.iter().position(|r| r.checked).unwrap();
        assert_eq!(picker.choices[index], current);
        for search in ["Моск", "moscoW", "Europe/Moscow"] {
            picker.query.set(search);
            let result = picker.build(Language::Russian, Some(0), current, 0);
            assert_eq!(picker.choices, [current]);
            assert!(result[0].label.ends_with("Москва"));
        }
        picker.query.set("New York");
        picker.build(Language::Russian, None, None, 0);
        assert_eq!(picker.choices, [Region::find("America/New_York")]);
        picker.query.set("not-a-zone");
        assert!(picker.build(Language::English, Some(0), current, 0)[0].disabled);
        assert!(picker.choices.is_empty());
        assert_eq!(offset_label(-210), "UTC−03:30");
    }
}

// The installed list is queried only on open. Its row order stays unchanged
// while files are edited in other windows.
impl SettingsApp {
    pub(super) fn language_pack(&mut self, cx: &mut AppCx, card: Rect, narrow: bool) {
        let lang = cx.settings.language;
        let label = lang.text("Языковые пакеты", "Language packs");
        let current = cx.ui.locale.active_tag().map(String::from);
        let t = cx.ui.theme;
        group(cx.ui, card);
        let bounds = card.inset_xy(14., 8.);
        let mut choice = Rect::new(bounds.right() - 190., bounds.y, 190., 38.);
        let mut title = Rect::new(bounds.x, bounds.y, bounds.w - 204., 38.);
        if narrow {
            title.w = bounds.w;
            choice = Rect::new(bounds.x, bounds.y + 38., bounds.w, 38.);
        }
        cx.ui.p.text_in(title, &text::LABEL_MD, label, t.ink, 0.);
        let builtin = lang.text("Встроенный", "Built-in");
        let key = cx.id("installed-locales");
        let sys = &mut *cx.sys;
        let active = current.as_deref();
        if let Some(row) =
            cx.ui
                .select_generated(key, choice, active.unwrap_or(builtin), false, |_| {
                    self.language_choices = crate::shell::locale::available(sys);
                    core::iter::once(MenuItem::new(builtin, None).checked(active.is_none()))
                        .chain(self.language_choices.iter().map(|tag| {
                            MenuItem::new(tag, None).checked(Some(tag.as_str()) == active)
                        }))
                        .collect()
                })
        {
            if row == 0 {
                cx.requests.push(Request::Locale("use builtin".into()));
            } else if let Some(tag) = self.language_choices.get(row - 1) {
                self.locale_id.set(tag);
                cx.requests.push(Request::Locale(format!("load {tag}")));
            }
        }
        let field = Rect::new(bounds.x, choice.bottom() + 12., bounds.w, 40.);
        let hint = lang.text(
            "Тег de-DE или путь к .orblang",
            "Tag de-DE or path to .orblang",
        );
        let submit = cx
            .ui
            .text_field(cx.id("locale-file"), field, &mut self.locale_id, hint, None)
            .clicked;
        let cols = if narrow { 2 } else { 4 };
        let w = (field.w + 8.) / cols as f32 - 8.;
        let actions = [
            ("new", lang.text("Создать", "Create")),
            ("edit", lang.text("Изменить", "Edit")),
            ("import", lang.text("Импорт", "Import")),
            ("load", lang.text("Включить", "Activate")),
        ];
        let typed = self.locale_id.text.trim();
        for (i, (verb, name)) in actions.into_iter().enumerate() {
            let button = Rect::new(
                bounds.x + (i % cols) as f32 * (w + 8.),
                field.bottom() + 10. + (i / cols) as f32 * 48.,
                w,
                40.,
            );
            let style = if verb == "load" {
                ButtonKind::Primary
            } else {
                ButtonKind::Neutral
            };
            let enter = submit
                && verb
                    == if typed.starts_with('/') {
                        "import"
                    } else {
                        "load"
                    };
            if cx
                .ui
                .button(
                    id2(cx.id("language-file"), i as u64),
                    button,
                    name,
                    style,
                    ButtonSize::Md,
                    None,
                )
                .clicked
                || enter
            {
                let arg = if typed.is_empty() && matches!(verb, "edit" | "load") {
                    active.unwrap_or("")
                } else {
                    typed
                };
                if arg.is_empty() {
                    cx.notify(Notice::new(label, hint, Status::Info));
                } else {
                    cx.requests.push(Request::Locale(format!("{verb} {arg}")));
                }
            }
        }
        if !narrow {
            cx.ui.p.text_in(
                Rect::new(bounds.x, bounds.bottom() - 36., bounds.w, 30.),
                &text::BODY_SM,
                lang.text(
                    "Переводы хранятся в папке Locales",
                    "Translations are stored in Locales",
                ),
                t.ink_muted,
                0.,
            );
        }
    }
}
