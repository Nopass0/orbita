use super::*;
use orbita_office::document::{Align, Role};
use orbita_scene::Item;

fn target(action: &str) -> Option<Hit> {
    if let Some(i) = TABS.iter().position(|k| *k == action) {
        return Some(Hit::Tab(i));
    }
    if let Some(i) = TOOLS.iter().position(|k| *k == action) {
        return Some(Hit::Tool(i));
    }
    match action {
        "undo" => Some(Hit::Undo),
        "redo" => Some(Hit::Redo),
        "export" => Some(Hit::Export),
        "save" => Some(Hit::Save),
        _ => None,
    }
}

impl View {
    fn status(&self, page: &Page, notice: &str) -> String {
        if let Some(error) = page.warning {
            if self.en {
                return error.to_string();
            }
            return match error {
                orbita_office::Error::Limit => "Достигнут предел размера",
                orbita_office::Error::Unsupported => "Проверьте формулу и ссылки на ячейки",
                _ => "Проверьте данные или выделение",
            }
            .into();
        }
        if !notice.is_empty() {
            return notice.into();
        }
        if let Some(range) = page.cells() {
            let (a, b) = (range.first(), range.last());
            let mut info = format!(
                "{range}    ·    {} × {}",
                b.row - a.row + 1,
                b.column - a.column + 1
            );
            if let Some(key) = page.sort_column() {
                let by = self.lang("Сортировка по", "Sort by");
                info.push_str(&format!(
                    "    ·    {by} {}    (Ctrl+K)",
                    Address::label(key)
                ));
            }
            return info;
        }
        if page.loaded && !page.modified() {
            return self
                .lang(
                    "Изменения будут сохранены в новой копии",
                    "Edits will be saved as a new copy",
                )
                .into();
        }
        let state = &page.state;
        match &state.file {
            File::Text(doc) => {
                let text = doc.text();
                let (from, to) = state.pos.range();
                if from != to {
                    format!("{}  {}", self.lang("Выделено", "Selected"), to - from)
                } else {
                    format!(
                        "{}  {}     ·     {}  {}",
                        self.lang("Слов", "Words"),
                        text.split_whitespace().count(),
                        self.lang("Знаков", "Characters"),
                        text.chars().count()
                    )
                }
            }
            File::Book(book) => format!(
                "{}   ·   {} {}",
                book.sheets[state.index].name,
                self.lang("Заполнено ячеек", "Filled cells"),
                book.sheets[state.index].cells.len()
            ),
            File::Slides(deck) => format!(
                "{} {} / {}      ·      16:9",
                self.lang("Слайд", "Slide"),
                state.index + 1,
                deck.slides.len()
            ),
        }
    }

    fn tools(&self, page: &Page) -> [&'static str; 8] {
        let s = &page.state;
        match &s.file {
            File::Text(doc) => {
                let (row, _) = crate::edit::text::at(doc, s.pos.range().0);
                let p = &doc.paragraphs[row];
                let role = match p.role {
                    Role::Body => self.lang("Текст", "Body"),
                    Role::Title => self.lang("Название", "Title"),
                    Role::Heading => self.lang("Заголовок", "Heading"),
                    Role::Quote => self.lang("Цитата", "Quote"),
                };
                let align = match p.align {
                    Align::Center => self.lang("По центру", "Center"),
                    Align::Left => self.lang("По левому", "Left"),
                    Align::Right => self.lang("По правому", "Right"),
                    Align::Justify => self.lang("По ширине", "Justify"),
                };
                if self.en {
                    [
                        role,
                        "Bold",
                        "Italic",
                        "Underline",
                        "Color",
                        align,
                        "A −",
                        "A +",
                    ]
                } else {
                    [
                        role,
                        "Жирный",
                        "Курсив",
                        "Линия",
                        "Цвет",
                        align,
                        "A −",
                        "A +",
                    ]
                }
            }
            File::Book(_) if self.en => [
                "‹  Sheet",
                "Sheet  ›",
                "+  Sheet",
                "Sum",
                "Average",
                "Minimum",
                "Maximum",
                "Count",
            ],
            File::Book(_) => [
                "‹  Лист",
                "Лист  ›",
                "+  Лист",
                "Сумма",
                "Среднее",
                "Минимум",
                "Максимум",
                "Счёт",
            ],
            File::Slides(_) if self.en => [
                "‹  Back",
                "Next  ›",
                "+  Slide",
                "Duplicate",
                "Delete",
                "Theme",
                "Title",
                "Play  ›",
            ],
            File::Slides(_) => [
                "‹  Назад",
                "Далее  ›",
                "+  Слайд",
                "Копия",
                "Удалить",
                "Тема",
                "Название",
                "Показ  ›",
            ],
        }
    }

    pub(super) fn control(&mut self, item: &Item, desk: &Desk, notice: &str, hover: Option<Hit>) {
        let mut s = item.style;
        let mut label = item.label.clone();
        let mut strong = false;
        let mut italic = false;
        let mut underline = false;
        let page = desk.page();
        let accent = self.tone(["blue", "green", "plum"][desk.active]);
        let hit = item.action.as_deref().and_then(target);
        if let Some(action) = hit {
            self.hits.push((s.rect, action));
            let hovered = Some(action) == hover;
            if hovered {
                s.background = Some(self.tone("hover"));
            }
            match action {
                Hit::Tab(i) => {
                    if self.en {
                        label = ["Write", "Sheets", "Slides"][i].into();
                    }
                    if desk.changed(i) {
                        label.push_str("  •");
                    }
                    if desk.active == i {
                        s.color = accent;
                        s.background = Some(self.tone("active"));
                        strong = true;
                    }
                }
                Hit::Undo | Hit::Redo => {
                    if self.en {
                        label = if action == Hit::Undo { "Undo" } else { "Redo" }.into();
                    }
                    if (action == Hit::Undo && !page.can_undo())
                        || (action == Hit::Redo && !page.can_redo())
                    {
                        s.color = self.tone("muted");
                    }
                }
                Hit::Save => {
                    if self.en {
                        label = "Save copy".into();
                    }
                    let base = match desk.active {
                        0 => [45, 91, 216],
                        1 => [7, 119, 99],
                        _ => [114, 61, 181],
                    };
                    s.background = Some(if hovered {
                        base.map(|v: u8| v.saturating_sub(15))
                    } else {
                        base
                    });
                    strong = true;
                }
                Hit::Export => {
                    label = format!(
                        "{} {}",
                        self.lang("Экспорт", "Export"),
                        if desk.active == 1 { "CSV" } else { "TXT" }
                    )
                }
                Hit::Tool(i) => {
                    label = self.tools(page)[i].into();
                    if let Some(key) = page.sort_column()
                        && i < 3
                    {
                        label = match i {
                            0 => self.lang("↑ По возр.", "↑ Ascending").into(),
                            1 => self.lang("↓ По убыв.", "↓ Descending").into(),
                            _ => format!(
                                "{} {}",
                                self.lang("Столбец", "Column"),
                                Address::label(key)
                            ),
                        };
                        s.color = accent;
                        strong = i == 2;
                    } else if desk.active == 0 {
                        let f = page.state.face;
                        strong = i == 1;
                        italic = i == 2;
                        underline = i == 3;
                        if matches!(i, 1..=3) && [f.bold, f.italic, f.underline][i - 1] {
                            s.background = Some(self.tone("highlight"));
                            s.color = accent;
                        }
                        if i == 4
                            && let Some(color) = f.color
                        {
                            s.color = rgb(color);
                        }
                    } else if (desk.active == 1 && i == 3) || (desk.active == 2 && i == 7) {
                        s.color = accent;
                        strong = true;
                    }
                }
                _ => {}
            }
        }
        match item.id.as_str() {
            "title" => strong = true,
            "name" => {
                label = if page.name.is_empty() {
                    if self.en {
                        ["Untitled document", "New workbook", "New presentation"][desk.active]
                    } else {
                        ["Новый документ", "Новая книга", "Новая презентация"][desk.active]
                    }
                    .into()
                } else {
                    page.name.clone()
                };
                strong = true;
            }
            "status" => {
                label = self.status(page, notice);
                if page.warning.is_some() {
                    s.color = self.tone("warning");
                }
            }
            "type" => {
                label = page.state.file.kind().extension().to_ascii_uppercase();
                s.color = accent;
                strong = true;
            }
            _ => {}
        }
        if let Some(bg) = s.background {
            self.fill(s.rect, s.radius, bg);
        }
        if !label.is_empty() {
            let f = if strong {
                &mut self.bold
            } else {
                &mut self.font
            };
            f.draw_run(&mut self.frame, s, &label, italic, underline);
        }
    }
}
