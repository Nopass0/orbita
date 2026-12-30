//! Quick filters share the request table's checked indices and text query.
//! The counts refer to the query before selecting a group. No response
//! bodies or second journal are retained to draw the controls.
use super::{Journal, NETWORK, Network, Rect, Tab, Ui, id2, query, table};
use crate::{anim::Ease, gfx::Paint, icons::Icon, input::Key, tokens::text, ui::CursorKind};
use alloc::{format, vec::Vec};
use core::cmp::Reverse;
use orbita_abi::appearance::Language;

// Stable SDK indices, independent of the user's HTML order.
const ALL: usize = 0;
const ERRORS: usize = 1;
const FETCH: usize = 2;
const MEDIA: usize = 3;
const DURATION: usize = 4;
const BYTES: usize = 5;

#[derive(Default, Copy, Clone, PartialEq, Eq)]
pub(super) struct Choice {
    group: usize,
    sort: Option<usize>,
}

impl Choice {
    fn toggle(&mut self, action: usize) {
        if action < DURATION {
            self.group = if self.group == action { ALL } else { action };
        } else {
            self.sort = (self.sort != Some(action)).then_some(action);
        }
    }

    pub(super) fn narrowed(self) -> bool {
        self.group != ALL
    }

    pub(super) fn collect(
        self,
        network: &Network,
        raw: &str,
        visible: &mut Vec<usize>,
    ) -> [usize; 4] {
        let mut counts = [0; 4];
        let lower = raw.to_lowercase();
        let Some(filter) = query::Query::parse(&lower) else {
            return counts;
        };
        let rows = &network.rows;
        for (index, row) in rows.iter().enumerate() {
            if !filter.matches(row, network) {
                continue;
            }
            let mut groups = [false; DURATION];
            groups[ALL] = true;
            groups[ERRORS] = query::error(row);
            groups[FETCH] = row.kind == "Fetch";
            groups[MEDIA] = matches!(row.kind, "Media" | "Part" | "VTT");
            for (count, member) in counts.iter_mut().zip(groups) {
                *count += usize::from(member);
            }
            if groups[self.group] {
                visible.push(index);
            }
        }
        // Unknown durations and failed transfers without a response body
        // come last. The ring index keeps ties in completion order.
        match self.sort {
            Some(DURATION) => visible.sort_unstable_by_key(|&i| (Reverse(rows[i].elapsed), i)),
            Some(BYTES) => visible.sort_unstable_by_key(|&i| {
                let row = &rows[i];
                (Reverse(row.failure.is_none().then_some(row.bytes)), i)
            }),
            _ => {}
        }
        counts
    }
}

fn labels(l: Language, compact: bool) -> [&'static str; 6] {
    [
        l.text("Все", "All"),
        l.text("Ошибки", "Errors"),
        "Fetch",
        l.text("Медиа", "Media"),
        if compact {
            l.text("мс", "ms")
        } else {
            l.text("Время", "Time")
        },
        if compact {
            l.text("Б", "B")
        } else {
            l.text("Размер", "Size")
        },
    ]
}

fn tips(l: Language) -> [&'static str; 6] {
    [
        l.text("Все совпадения  F6", "All matches  F6"),
        l.text(
            "Ошибки HTTP, сети и блокировки  F6",
            "HTTP errors, network failures and blocks  F6",
        ),
        l.text("Запросы Fetch  F6", "Fetch requests  F6"),
        l.text(
            "Медиа, фрагменты и субтитры  F6",
            "Media, segments and subtitles  F6",
        ),
        l.text("Сначала долгие запросы  F7", "Slowest requests first  F7"),
        l.text(
            "Сначала большие ответы  F8",
            "Largest decoded responses first  F8",
        ),
    ]
}

struct Layout {
    buttons: [Rect; 6],
    labels: [&'static str; 6],
    counts: bool,
}

impl Layout {
    fn fit(ui: &Ui, l: Language, r: Rect) -> Option<Self> {
        let order = ui.views.browser.requests;
        let n = order.iter().len();
        if n == 0 {
            return None;
        }
        // Reserve two digits even at zero so that live traffic never
        // shifts a button between pointer down and pointer up.
        let min = if ui.touch { 40. } else { 34. };
        let two = ui.p.measure(&text::MONO_SM, "00") + 5.;
        for (compact, counts) in [(false, true), (true, true), (true, false)] {
            let labels = labels(l, compact);
            let mut widths = [0.; 6];
            for i in order.iter() {
                let extra = if i >= DURATION {
                    14.
                } else if counts {
                    two
                } else {
                    0.
                };
                widths[i] = (ui.p.measure(&text::LABEL_SM, labels[i]) + extra + 12.).max(min);
            }
            let free = r.w - widths.iter().sum::<f32>();
            if free < 0. {
                continue;
            }
            let extra = (free / n as f32).min(32.);
            let mut buttons = [Rect::ZERO; 6];
            let mut x = r.x;
            for i in order.iter() {
                let w = widths[i] + extra;
                buttons[i] = Rect::new(x, r.y, w, r.h);
                x += w;
            }
            return Some(Self {
                buttons,
                labels,
                counts,
            });
        }
        None
    }
}

impl Journal {
    fn shortcut(&self, ui: &Ui, scope: u64) -> Option<usize> {
        if ui.keys_taken || ui.focus != Some(table(scope, NETWORK)) {
            return None;
        }
        let pressed = |n| {
            ui.input
                .pressed_with(Key::F(n), |m| m == Default::default())
        };
        let order = ui.views.browser.requests;
        if pressed(6) {
            let groups = || order.iter().filter(|&i| i < DURATION);
            let pos = groups().position(|i| i == self.choice.group);
            return pos
                .and_then(|at| groups().nth(at + 1))
                .or_else(|| groups().next());
        }
        if pressed(7) && order.contains(DURATION) {
            return Some(DURATION);
        }
        if pressed(8) && order.contains(BYTES) {
            return Some(BYTES);
        }
        None
    }

    pub(super) fn request_bar(
        &mut self,
        ui: &mut Ui,
        scope: u64,
        tab: &Tab,
        r: Rect,
        scroll: &mut f32,
    ) -> Rect {
        let d = ui.views.browser;
        let order = d.requests;
        let mut next = self.choice;
        // Respect a live edit that removed a formerly selected action.
        if !order.contains(next.group) {
            next.group = ALL;
        }
        next.sort = next.sort.filter(|i| order.contains(*i));
        let l = tab.language;
        let height = if ui.touch {
            d.requests_height.max(40.)
        } else {
            d.requests_height
        };
        let (bar, below) = r.split_top(height);
        let layout = if self.detail || below.h < d.network_height {
            None
        } else {
            Layout::fit(ui, l, bar.inset_xy(6., 0.))
        };
        let key = |i| id2(scope, 0x180 + i as u64);
        let mut hovered = [false; 6];
        if let Some(layout) = &layout {
            let mut chosen = self.shortcut(ui, scope);
            for i in order.iter() {
                let rect = layout.buttons[i];
                let hit = ui.interact(key(i), rect);
                if hit.hovered {
                    hovered[i] = true;
                    ui.cursor = CursorKind::Hand;
                    ui.show_tooltip(tips(l)[i], rect);
                }
                if hit.clicked && !ui.panning() {
                    chosen = Some(i);
                }
            }
            if let Some(action) = chosen {
                next.toggle(action);
                ui.focus = Some(table(scope, NETWORK));
                ui.keys_taken = true;
                ui.hide_keyboard = true;
                ui.anims.mark_active();
            }
        }
        if self.choice != next {
            self.choice = next;
            self.signature = None;
            self.update(tab, NETWORK, scroll);
            // Keep the same request selected when sorting if it still
            // exists. An unrelated request must not inherit its selection.
            let pos = self.visible.iter().position(|i| self.picked(*i));
            *scroll = pos.unwrap_or(0) as f32 * d.network_height;
        }
        let Some(layout) = layout else { return r };
        let t = ui.theme;
        for i in order.iter() {
            let selected = self.choice.group == i || self.choice.sort == Some(i);
            let rect = layout.buttons[i].inset_xy(2., 4.);
            let on = ui.anim(
                id2(key(i), 1),
                if selected { 1. } else { 0. },
                d.inspect_motion,
                Ease::Soft,
            );
            let hover = ui.hover_t(key(i), hovered[i]);
            let tone = if i == ERRORS && self.counts[i] > 0 {
                t.danger
            } else {
                t.accent_text
            };
            let ink = t.ink_muted.mix(tone, on);
            let fill = t.ink.mix(tone, on).fade(0.045 + 0.11 * on + 0.06 * hover);
            ui.p.rect(rect, d.requests_radius.min(rect.h / 2.), Paint::Solid(fill));
            let label = layout.labels[i];
            let name_width = ui.p.measure(&text::LABEL_SM, label);
            let name = if i >= DURATION {
                let cell = rect.center_box(name_width + 14., rect.h);
                let (name, arrow) = cell.split_left(name_width);
                ui.icon(Icon::IChevD, arrow.center_box(12., 12.), ink);
                name
            } else if layout.counts {
                let count = format!("{}", self.counts[i]);
                let width = ui.p.measure(&text::MONO_SM, &count);
                let cell = rect.center_box(name_width + width + 5., rect.h);
                let (name, rest) = cell.split_left(name_width);
                let color = if i == ERRORS && self.counts[i] > 0 {
                    tone
                } else {
                    ink
                };
                ui.p.text_in(rest, &text::MONO_SM, &count, color, 1.);
                name
            } else {
                rect
            };
            ui.p.text_in(name, &text::LABEL_SM, label, ink, 0.5);
        }
        below
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        FrameInput,
        apps::browser::{HttpProgress, design::Design, inspect::Reply},
        input::MouseButtons,
        tokens,
    };
    use alloc::{string::String, vec};

    #[test]
    fn groups_sort_unknown_measurements_last_and_keep_completion_order_for_ties() {
        let mut net = Network::default();
        let url = "https://media.test/file.mp4?ticket=hidden";
        for (kind, size, elapsed) in [
            ("Fetch", 10, 0),
            ("Doc", 0, 100),
            ("VTT", 4, 20),
            ("Part", 4, 20),
            ("Media", 8, 70),
        ] {
            net.record(
                url,
                kind,
                "GET",
                Reply::Response(&HttpProgress::Complete {
                    url: url.into(),
                    status: 200,
                    content_type: String::new(),
                    wire_length: None,
                    content_range: None,
                    body: vec![0; size],
                }),
                (10, elapsed + 10),
            );
        }
        net.record(url, "Part", "GET", Reply::Blocked, (0, 30));
        let mut choice = Choice::default();
        let mut visible = Vec::new();
        for (button, expected) in [
            (DURATION, &[1, 4, 2, 3, 0, 5][..]),
            (BYTES, &[0, 4, 2, 3, 1, 5]),
            (MEDIA, &[4, 2, 3, 5]),
            (ERRORS, &[5]),
            (FETCH, &[0]),
            (ALL, &[0, 4, 2, 3, 1, 5]),
            (BYTES, &[0, 1, 2, 3, 4, 5]),
        ] {
            choice.toggle(button);
            visible.clear();
            assert_eq!(choice.collect(&net, "", &mut visible), [6, 1, 1, 4]);
            assert_eq!(visible, expected);
        }
        choice.toggle(MEDIA);
        visible.clear();
        assert_eq!(
            choice.collect(&net, "size:>=4 -type:vtt", &mut visible),
            [3, 0, 1, 2]
        );
        assert_eq!(visible, [3, 4]);
    }

    #[test]
    fn buttons_fit_both_languages_and_do_not_steal_space_from_one_remaining_row() {
        let mut ui = Ui::new();
        let tab = Tab::blank(9);
        for (touch, width) in [(true, 390.), (false, 285.), (false, 720.)] {
            for l in [Language::Russian, Language::English] {
                ui.touch = touch;
                ui.begin(&FrameInput {
                    width: 800,
                    height: 360,
                    time: ui.now + 0.1,
                    scale: 1.,
                    ..Default::default()
                });
                let r = Rect::new(6., 8., width - 12., 40.);
                let layout = Layout::fit(&ui, l, r).unwrap();
                let mut left = r.x;
                for (i, rect) in layout.buttons.iter().enumerate() {
                    assert!(rect.x >= left && rect.right() <= r.right() + 0.01);
                    assert!(rect.w >= if touch { 40. } else { 34. });
                    assert!(rect.w >= ui.p.measure(&text::LABEL_SM, layout.labels[i]) + 12.);
                    left = rect.right();
                }
                if width >= 390. {
                    assert!(layout.counts);
                }
                let small = Rect::new(0., 0., width, ui.views.browser.network_height);
                let mut log = Journal::default();
                assert_eq!(log.request_bar(&mut ui, 10, &tab, small, &mut 0.), small);
                ui.end();
            }
        }
    }

    #[test]
    fn pointer_controls_follow_html_order_and_an_edit_cannot_leave_hidden_filters() {
        const HTML: &str = include_str!("../../../../../../../assets/apps/browser/v1/layout.html");
        const CSS: &str = include_str!("../../../../../../../assets/apps/browser/v1/style.css");
        let base = HTML.split_once("<nav id=\"browser-requests\">").unwrap().0;
        let subset = format!(
            "{base}<nav id=\"browser-requests\"><button data-action=\"bytes\"></button>\
            <button data-action=\"errors\"></button></nav></main>"
        );
        let old = format!("{base}</main>");
        let mut tab = Tab::blank(9);
        tab.resources
            .network
            .record("https://a.test/", "Doc", "GET", Reply::Blocked, (10, 20));
        let area = Rect::new(0., 0., 389., 220.);
        for touch in [false, true] {
            let mut ui = Ui::new();
            ui.touch = touch;
            ui.look.animations = false;
            ui.theme = if touch { tokens::LIGHT } else { tokens::DARK };
            ui.views.browser = Design::parse(&subset, CSS).unwrap();
            let mut log = Journal::default();
            let mut scroll = 0.;
            log.update(&tab, NETWORK, &mut scroll);
            let rects =
                Layout::fit(&ui, tab.language, area.split_top(40.).0.inset_xy(6., 0.)).unwrap();
            assert!(rects.buttons[BYTES].x < rects.buttons[ERRORS].x);
            for action in [BYTES, ERRORS] {
                for down in [true, false] {
                    ui.begin(&FrameInput {
                        width: 390,
                        height: 300,
                        scale: 1.,
                        time: ui.now + 0.15,
                        mouse: Some(rects.buttons[action].center()),
                        buttons: MouseButtons(if down { MouseButtons::LEFT } else { 0 }),
                        ..Default::default()
                    });
                    let rest = log.request_bar(&mut ui, 10, &tab, area, &mut scroll);
                    assert!(rest.h < area.h && rest.bottom() == area.bottom());
                    ui.end();
                }
            }
            assert_eq!(log.choice.group, ERRORS);
            assert_eq!(log.choice.sort, Some(BYTES));
            assert_eq!(ui.focus, Some(table(10, NETWORK)));
            ui.views.browser = Design::parse(&old, CSS).unwrap();
            ui.begin(&FrameInput {
                width: 390,
                height: 300,
                scale: 1.,
                time: ui.now + 0.2,
                ..Default::default()
            });
            assert_eq!(log.request_bar(&mut ui, 10, &tab, area, &mut scroll), area);
            assert_eq!(log.choice.group, ALL);
            assert_eq!(log.choice.sort, None);
            ui.end();
        }
    }
}
