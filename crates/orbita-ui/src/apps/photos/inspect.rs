//! Metadata and a luminance histogram of the actual decoded picture.
use super::{Photos, Picture};
use crate::{
    apps::AppCx,
    geom::Rect,
    gfx::Paint,
    icons::Icon,
    tokens::{Theme, text},
    ui::Ui,
};
use alloc::{format, string::String, vec, vec::Vec};
use orbita_abi::appearance::Language;

pub(super) fn byte_size(n: usize, lang: Language) -> String {
    if n < 1024 {
        format!("{} {}", n, lang.text("Б", "B"))
    } else if n < 1024 * 1024 {
        format!("{:.1} {}", n as f32 / 1024., lang.text("КиБ", "KiB"))
    } else {
        format!("{:.2} {}", n as f32 / 1048576., lang.text("МиБ", "MiB"))
    }
}

fn fields(pic: &Picture, l: Language) -> Vec<(&'static str, String)> {
    let (w, h) = pic.image.dimensions();
    let mut rows = vec![
        (l.text("Размер", "Dimensions"), format!("{w} × {h}")),
        (
            l.text("Файл", "File"),
            format!("{} · {}", pic.kind, byte_size(pic.bytes, l)),
        ),
    ];
    if pic.turns != 0 {
        rows.push((
            l.text("Поворот", "Rotation"),
            format!("{}°", u16::from(pic.turns) * 90),
        ));
    }
    let cam = &pic.camera;
    if !cam.time.is_empty() {
        rows.push((l.text("Снято", "Taken"), cam.time.clone()));
    }
    if !cam.make.is_empty() && !cam.model.starts_with(&cam.make) {
        rows.push((l.text("Марка", "Make"), cam.make.clone()));
    }
    if !cam.model.is_empty() {
        rows.push((l.text("Камера", "Camera"), cam.model.clone()));
    }
    if let Some((num, den)) = cam.focal {
        rows.push((
            l.text("Фокусное", "Focal length"),
            format!("{:.1} {}", num as f32 / den as f32, l.text("мм", "mm")),
        ));
    }
    if let Some((num, den)) = cam.exposure {
        let unit = l.text("с", "s");
        let t = if num != 0 && num < den {
            format!("1/{:.0} {unit}", den as f32 / num as f32)
        } else {
            format!("{:.2} {unit}", num as f32 / den as f32)
        };
        rows.push((l.text("Выдержка", "Shutter"), t));
    }
    if let Some((num, den)) = cam.aperture {
        rows.push((
            l.text("Диафрагма", "Aperture"),
            format!("f/{:.1}", num as f32 / den as f32),
        ));
    }
    if let Some(iso) = cam.iso {
        rows.push(("ISO", format!("{iso}")));
    }
    rows
}

fn graph(ui: &mut Ui, t: Theme, r: Rect, hist: &[u32; 64]) {
    ui.p.rect(r, 10., Paint::Solid(t.ink.fade(0.045)));
    let plot = r.inset(9.);
    let max = hist.iter().copied().max().unwrap_or_default().max(1) as f32;
    let step = plot.w / hist.len() as f32;
    for (i, n) in hist.iter().enumerate() {
        let height = (plot.h * libm::sqrtf(*n as f32 / max)).max(1.);
        let bar = Rect::new(
            plot.x + i as f32 * step,
            plot.bottom() - height,
            step + 0.1,
            height,
        );
        ui.p.rect(bar, 0., Paint::Solid(t.accent_text.fade(0.76)));
    }
}

impl Photos {
    pub(super) fn inspector(&mut self, cx: &mut AppCx, pane: Rect, t: Theme, bottom: bool) {
        let l = cx.settings.language;
        let d = cx.ui.views.photos;
        let radius = if bottom { 20. } else { 0. };
        let sheet = Rect::new(pane.x, pane.y, pane.w, pane.h + radius);
        cx.ui
            .p
            .rect(sheet, radius, Paint::Solid(d.floating.color(t)));
        cx.ui.p.stroke_rect(sheet, radius, 1., t.stroke_subtle);
        let (header, body) = pane
            .inset_xy(14., 6.)
            .split_top(if bottom { 50. } else { 40. });
        let (title, close) = header.split_right(header.h);
        cx.ui.p.text_in(
            title.inset_xy(3., 0.),
            &text::TITLE_MD,
            l.text("Сведения", "Info"),
            t.ink,
            0.,
        );
        let response = cx.ui.interact(cx.id("photo-hide-info"), close);
        let dot = close.center_box(30., 30.);
        cx.ui.p.rect(
            dot,
            15.,
            Paint::Solid(t.ink.fade(if response.hovered { 0.13 } else { 0.055 })),
        );
        cx.ui.icon(Icon::IClose, dot.center_box(14., 14.), t.ink);
        if response.hovered {
            cx.ui.cursor = crate::ui::CursorKind::Hand;
        }
        if response.clicked {
            self.info = false;
            cx.ui.anims.mark_active();
        }
        let Some(pic) = &self.image else { return };
        let Some(entry) = self.album.selected() else {
            return;
        };
        let fields = fields(pic, l);
        let content = 148. + fields.len() as f32 * 30.;
        let scroll_id = cx.id("photo-info-scroll");
        let offset = cx
            .ui
            .scroll(scroll_id, body, content, &mut self.info_scroll);
        cx.ui.push_clip(body, 0.);
        let mut row = body.inset_xy(3., 0.);
        row.y -= offset;
        row.h = 22.;
        let name = entry.name();
        let title = cx.ui.p.ellipsize(&text::TITLE_SM, name, row.w);
        cx.ui.p.text_in(row, &text::TITLE_SM, &title, t.ink, 0.);
        row.y += 20.;
        let place = if entry.stock.is_some() {
            l.text("Обои Orbita", "Orbita wallpapers")
        } else {
            entry.path.rsplit_once('/').map_or("", |p| p.0)
        };
        let subtitle = cx.ui.p.ellipsize(&text::LABEL_SM, place, row.w);
        cx.ui
            .p
            .text_in(row, &text::LABEL_SM, &subtitle, t.ink_muted, 0.);
        if cx.ui.hovering(row) {
            cx.ui.show_tooltip(&entry.path, row);
        }
        row.y += 32.;
        row.h = 74.;
        graph(cx.ui, t, row, &pic.histogram);
        if cx.ui.hovering(row) {
            cx.ui.show_tooltip(
                l.text("Распределение яркости", "Luminance distribution"),
                row,
            );
        }
        row.y += 86.;
        row.h = 30.;
        for (key, value) in fields {
            let (label, cell) = row.split_left(cx.ui.p.measure(&text::LABEL_SM, key) + 8.);
            cx.ui
                .p
                .text_in(label, &text::LABEL_SM, key, t.ink_muted, 0.);
            let shown = cx.ui.p.ellipsize(&text::LABEL_13, &value, cell.w);
            cx.ui.p.text_in(cell, &text::LABEL_13, &shown, t.ink, 1.);
            if value != shown && cx.ui.hovering(cell) {
                cx.ui.show_tooltip(&value, cell);
            }
            cx.ui
                .p
                .rect(row.split_bottom(1.).1, 0., Paint::Solid(t.stroke_subtle));
            row.y += 30.;
        }
        cx.ui.pop_clip();
    }
}
