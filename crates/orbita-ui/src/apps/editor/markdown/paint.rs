//! Only visible rows emit paint commands or receive pointer input.
use super::layout::{Page, Shape, Tone};
use crate::{
    apps::{AppCx, AppKind, Request},
    geom::{Radii, Rect, Vec2},
    gfx::Paint,
    icons::Icon,
    shell::{Notice, Status},
    tokens::text,
    ui::{CursorKind, id2},
};
use alloc::string::String;

impl Page {
    pub fn paint(
        &self,
        cx: &mut AppCx,
        origin: Vec2,
        area: Rect,
        tab: u64,
        lines: &[String],
        enabled: bool,
        copied: &mut Option<(usize, f64)>,
    ) {
        let t = cx.ui.theme;
        let radius = cx.ui.views.editor.reader_radius;
        let top = area.y - origin.y;
        let base = id2(cx.id("md-copy"), tab);
        let lang = cx.settings.language;
        let first = self.blocks.partition_point(|b| b.bounds.bottom() < top);
        for (i, block) in self.blocks.iter().enumerate().skip(first) {
            let r = block.bounds.translate(origin);
            if r.y >= area.bottom() {
                break;
            }
            match &block.shape {
                Shape::Divider => {
                    cx.ui
                        .p
                        .rect(r.center_box(r.w, 1.), 0., Paint::Solid(t.stroke_default))
                }
                Shape::Bullet => {
                    cx.ui
                        .p
                        .rect(r.center_box(6., 6.), 3., Paint::Solid(t.accent_line))
                }
                Shape::Check(done) => {
                    let tile = r.center_box(16., 16.);
                    if *done {
                        cx.ui.p.rect(tile, 5., Paint::Solid(t.accent));
                        cx.ui.icon(Icon::ICheck, tile.inset(2.), t.on_accent);
                    } else {
                        cx.ui.p.rect_ex(
                            tile,
                            Radii::all(5.),
                            Paint::Solid(t.surface_raised),
                            1.,
                            t.stroke_default,
                        );
                    }
                }
                Shape::Number(n) => {
                    let value = n.trim_end_matches(['.', ')']);
                    let size = (r.h - 2.).clamp(16., 26.);
                    let badge = r.center_box((r.w - 4.).max(size), size);
                    cx.ui.p.rect(badge, size * 0.5, Paint::Solid(t.accent_soft));
                    cx.ui
                        .p
                        .text_in(badge, &text::LABEL_13, value, t.accent_text, 0.5);
                }
                Shape::Aside { warning } => {
                    let tone = if *warning { t.warning } else { t.accent_line };
                    cx.ui.p.rect(r, radius, Paint::Solid(tone.fade(0.09)));
                    cx.ui.p.rect(
                        Rect::new(r.x + 1., r.y + 8., 3., (r.h - 16.).max(0.)),
                        2.,
                        Paint::Solid(tone),
                    );
                }
                Shape::Code {
                    language,
                    lines: source,
                } => {
                    cx.ui.p.rect_ex(
                        r,
                        Radii::all(radius),
                        Paint::Solid(t.surface_sunken),
                        1.,
                        t.stroke_subtle,
                    );
                    let (bar, _) = r.split_top(38.);
                    cx.ui.p.rect(
                        Rect::new(r.x + 14., bar.bottom() - 1., (r.w - 28.).max(0.), 1.),
                        0.,
                        Paint::Solid(t.stroke_subtle),
                    );
                    let (rest, copy) = bar.split_right(41.);
                    let (mark, title) = rest.split_left(39.);
                    cx.ui
                        .icon(Icon::ICode, mark.center_box(16., 16.), t.ink_muted);
                    let caption = if language.is_empty() {
                        lang.text("Код", "Code")
                    } else {
                        language
                    };
                    cx.ui
                        .p
                        .text_in(title, &text::LABEL_13, caption, t.ink_muted, 0.);
                    let success =
                        copied.is_some_and(|(which, till)| which == i && cx.ui.now < till);
                    let id = id2(base, i as u64);
                    let response = if enabled {
                        cx.ui.interact(id, copy)
                    } else {
                        Default::default()
                    };
                    if response.hovered {
                        cx.ui.cursor = CursorKind::Hand;
                        cx.ui.show_tooltip(
                            if success {
                                lang.text("Скопировано", "Copied")
                            } else {
                                lang.text("Скопировать код", "Copy code")
                            },
                            copy,
                        );
                    }
                    let hover = cx.ui.hover_t(id, response.hovered);
                    cx.ui.p.rect(
                        copy.center_box(30., 29.),
                        8.,
                        Paint::Solid(t.stroke_default.fade(hover)),
                    );
                    cx.ui.icon(
                        if success { Icon::ICheck } else { Icon::ICopy },
                        copy.center_box(16., 16.),
                        if success { t.success } else { t.ink_muted },
                    );
                    if response.clicked && !cx.ui.panning() {
                        let source = &lines[source.clone()];
                        let bytes = source.iter().map(String::len).sum::<usize>()
                            + source.len().saturating_sub(1);
                        if bytes <= crate::clipboard::MAX_TEXT_BYTES
                            && cx.ui.clipboard.set_text(&source.join("\n")).is_ok()
                        {
                            *copied = Some((i, cx.ui.now + 1.6));
                        } else {
                            cx.notify(Notice::new(
                                lang.text("Не удалось скопировать", "Could not copy"),
                                lang.text(
                                    "Блок кода больше 64 КиБ",
                                    "Code block is larger than 64 KiB",
                                ),
                                Status::Warning,
                            ));
                        }
                    }
                }
            }
        }
        let first = self.runs.partition_point(|run| run.bounds.bottom() < top);
        let base = id2(cx.id("md-link"), tab);
        for (i, run) in self.runs.iter().enumerate().skip(first) {
            let rect = run.bounds.translate(origin);
            if rect.y >= area.bottom() {
                break;
            }
            let ink = match run.tone {
                Tone::Heading => t.ink,
                Tone::Body | Tone::Code => t.ink,
                Tone::Emphasis => t.accent_text,
                Tone::InlineCode => {
                    cx.ui
                        .p
                        .rect(rect.inset_xy(-3., 1.5), 5., Paint::Solid(t.accent_soft));
                    t.accent_text
                }
                Tone::Strike => {
                    cx.ui
                        .p
                        .rect(rect.center_box(rect.w, 1.), 0., Paint::Solid(t.ink_muted));
                    t.ink_muted
                }
                Tone::Link(index) => {
                    let url = &self.links[index];
                    let id = id2(base, i as u64);
                    let hit = if enabled {
                        cx.ui.interact(id, rect)
                    } else {
                        Default::default()
                    };
                    if hit.hovered {
                        cx.ui.cursor = CursorKind::Hand;
                        cx.ui.show_tooltip(url, rect);
                    }
                    if hit.clicked && !cx.ui.panning() {
                        cx.requests
                            .push(Request::Open(AppKind::Browser, Some(url.clone())));
                    }
                    let k = cx.ui.hover_t(id, hit.hovered);
                    cx.ui.p.rect(
                        Rect::new(rect.x, rect.bottom() - 3., rect.w, 1. + k),
                        1.,
                        Paint::Solid(t.accent_line.fade(0.55 + 0.45 * k)),
                    );
                    t.accent_text
                }
            };
            cx.ui
                .p
                .text(Vec2::new(rect.x, rect.y), &run.font, &run.text, ink);
        }
    }
}
