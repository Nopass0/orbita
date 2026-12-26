//! Virtualized composed tree and a bounded cascade view. CSS matching is
//! repeated only for the current ancestry when geometry or selection changes.
use super::super::{Document, dom::Node};
use super::*;
const FOLDS: usize = 128;

fn hex(c: Color) -> String {
    let byte = |v: f32| (v * 255. + 0.5) as u8;
    format!("#{:02X}{:02X}{:02X}", byte(c.r), byte(c.g), byte(c.b))
}

fn declaration_columns(row: Rect) -> (Rect, Rect) {
    let area = row.inset_xy(12., 0.);
    let name_width = ((area.w - 12.).max(0.) * 0.46).min(160.);
    let (name, rest) = area.split_left(name_width);
    (name, rest.split_left(12.).1)
}

fn selector(n: &Node) -> String {
    let mut out = label(&n.tag, 30);
    if let Some(id) = n.attr("id") {
        out.push('#');
        out.push_str(&label(id, 36));
    }
    for class in n.classes().take(3) {
        out.push('.');
        out.push_str(&label(class, 32));
    }
    out
}

impl Inspector {
    fn tree(&mut self, doc: &Document) {
        let tree = &doc.tree;
        let signature = (doc.geometry_revision, tree.nodes.len());
        if self.signature == Some(signature) {
            return;
        }
        self.signature = Some(signature);
        self.dom.clear();
        let mut ends = Vec::new();
        let mut i = 0;
        while i < tree.nodes.len() {
            while ends.last().is_some_and(|&end| end <= i) {
                ends.pop();
            }
            let n = &tree.nodes[i];
            if n.tag != "#text" || !n.text.trim().is_empty() {
                self.dom.push((i, ends.len()));
            }
            if n.end > i + 1 {
                if self.folded.contains(&n.key) {
                    i = n.end;
                    continue;
                }
                ends.push(n.end);
            }
            i += 1;
        }
        if self.picked.and_then(|key| tree.index(key)).is_none() {
            self.picked = tree.nodes.get(tree.body).map(|n| n.key);
        }
    }
    fn toggle(&mut self, key: u32) {
        self.signature = None;
        if let Some(i) = self.folded.iter().position(|k| *k == key) {
            self.folded.swap_remove(i);
        } else {
            if self.folded.len() >= FOLDS {
                self.folded.remove(0);
            }
            self.folded.push(key);
        }
    }

    pub(super) fn elements(&mut self, ui: &mut Ui, id: u64, tab: &mut Tab, r: Rect) {
        let tree = &tab.document.tree;
        let t = ui.theme;
        let l = tab.language;
        self.tree(&tab.document);
        let step = if ui.touch { 34. } else { 25. };
        if self.dom.is_empty() {
            ui.p.text_in(
                r,
                &text::BODY_MD,
                l.text("Нет элементов HTML", "No HTML elements"),
                t.ink_muted,
                0.5,
            );
            return;
        }
        let (r, footer) = r.split_bottom(32.);
        if self.reveal {
            self.reveal = false;
            if let Some((i, _)) = self
                .dom
                .iter()
                .enumerate()
                .find(|(_, (i, _))| Some(tree.nodes[*i].key) == self.picked)
            {
                self.scroll[ELEMENTS] = (i as f32 * step - r.h * 0.30).max(0.);
            }
        }
        ui.push_clip(r, 0.);
        for (i, row) in content(ui, id, r, &mut self.scroll[ELEMENTS], self.dom.len(), step) {
            let (node, depth) = self.dom[i];
            let n = &tree.nodes[node];
            let key = id2(id, u64::from(n.key));
            let row = row.inset_xy(6., 0.);
            let selected = self.picked == Some(n.key);
            let (indent, label_area) = row.split_left((12. * depth as f32 + 24.).min(row.w * 0.45));
            if selected || ui.hovering(row) {
                ui.p.rect(
                    row,
                    6.,
                    Paint::Solid(t.accent.fade(if selected { 0.16 } else { 0.07 })),
                );
            }
            if n.end > node + 1 {
                let collapsed = self.folded.contains(&n.key);
                if action(
                    ui,
                    id2(key, 1),
                    indent.split_right(24.).1,
                    if collapsed {
                        Icon::IChevR
                    } else {
                        Icon::IChevD
                    },
                    if collapsed {
                        l.text("Развернуть", "Expand")
                    } else {
                        l.text("Свернуть", "Collapse")
                    },
                    false,
                ) {
                    self.toggle(n.key);
                    ui.anims.mark_active();
                }
            }
            let line = if n.tag == "#text" {
                format!("“{}”", label(n.text.trim(), 112))
            } else {
                let mut name = format!("<{}", selector(n));
                if n.host {
                    name.push_str(" #shadow");
                }
                if n.assigned {
                    name.push_str(" → slot");
                }
                name.push('>');
                name
            };
            let hit = ui.interact(key, label_area);
            mono(
                ui,
                label_area,
                &line,
                if n.tag == "#text" {
                    t.ink_muted
                } else if selected {
                    t.accent_text
                } else {
                    t.ink
                },
            );
            if hit.hovered {
                ui.cursor = CursorKind::Hand;
            }
            if hit.clicked && !ui.panning() {
                self.select(n.key);
                if let Some(g) = tab
                    .document
                    .boxes
                    .iter()
                    .position(|b| b.node == node)
                    .and_then(|i| tab.layout.boxes.get(i))
                {
                    let y = g.bounds.y;
                    let height = tab.document.view.height * tab.prefs.zoom as f32 / 100.;
                    if y < tab.visible_scroll || y >= tab.visible_scroll + height - 10. {
                        tab.scroll = (y - height * 0.24).max(0.);
                    }
                }
            }
        }
        ui.pop_clip();
        ui.p.rect(footer, 0., Paint::Solid(t.accent.fade(0.055)));
        if let Some(i) = self.picked.and_then(|key| tree.index(key)) {
            let n = &tree.nodes[i];
            let address = format!("$0   {}", selector(n));
            let (area, button) = footer.inset_xy(10., 0.).split_right(30.);
            mono(ui, area, &address, t.accent_text);
            if ui.views.browser.inspector.contains(STYLES)
                && action(
                    ui,
                    id2(id, 0x100_0000_0000),
                    button,
                    Icon::IPalette,
                    l.text("Стили элемента", "Element styles"),
                    false,
                )
            {
                self.panel = STYLES;
            }
        }
    }

    pub(super) fn outline_box(&self, doc: &Document, i: usize) -> Option<usize> {
        let node = &doc.tree.nodes[i];
        let current = self.style_key == Some((node.key, doc.geometry_revision));
        if current && let Some(index) = self.style_box {
            let element = doc.boxes.get(index)?;
            // The CSS panel describes the parent of a text node. Hovering
            // that node must still highlight the text fragment, not its parent.
            if element.node == i && !matches!(element.kind, Kind::Lines { .. }) {
                return Some(index);
            }
        }
        doc.boxes.iter().position(|el| {
            el.node == i && el.decor.generated == 0 && !matches!(el.kind, Kind::Lines { .. })
        })
    }

    fn cascade(&mut self, doc: &Document, i: usize) {
        let n = &doc.tree.nodes[i];
        let key = (n.key, doc.geometry_revision);
        if self.style_key == Some(key) {
            return;
        }
        self.style_key = Some(key);
        self.styles.clear();
        let index = if n.tag == "#text" { n.parent } else { i };
        let el = &doc.tree.nodes[index];
        self.style_box = doc
            .boxes
            .iter()
            .position(|b| b.node == index && b.decor.generated == 0);
        self.grid.bind(doc, self.style_box);
        if let Some(b) = self.style_box.map(|i| &doc.boxes[i]) {
            use taffy::prelude::Display;
            let display = match b.layout.display {
                Display::Flex => "flex",
                Display::Grid => "grid",
                Display::Block => "block",
                _ => "none",
            };
            self.styles.push(("display".into(), display.into()));
            self.styles
                .push(("font-size".into(), format!("{:.1}px", b.ink.text.size)));
            if let Some(c) = b.ink.color {
                self.styles.push(("color".into(), hex(c)));
            }
            if let Some(Paint::Solid(c)) = b.decor.fill {
                self.styles.push(("background".into(), hex(c)));
            }
        }
        self.styles.push(("CSS".into(), selector(el)));
        let mut ancestry = Vec::new();
        let mut at = index;
        for _ in 0..96 {
            if at == 0 {
                break;
            }
            at = doc.tree.nodes[at].parent;
            ancestry.push(at);
        }
        let mut cascade = doc.sheet.resolve(doc.view);
        for ancestor in ancestry.iter().rev() {
            cascade.apply(&doc.tree, *ancestor, |_, _| {});
        }
        cascade.apply(&doc.tree, index, |name, v| {
            if self.styles.len() < 128 {
                let value = if v.contains("url(") {
                    "url(…)".into()
                } else {
                    label(v, 135)
                };
                self.styles.push((label(name, 48), value));
            }
        });
    }

    pub(super) fn properties(&mut self, ui: &mut Ui, id: u64, tab: &Tab, r: Rect) {
        let doc = &tab.document;
        let t = ui.theme;
        let l = tab.language;
        let node = self
            .picked
            .and_then(|key| doc.tree.index(key))
            .unwrap_or(doc.tree.body);
        let Some(n) = doc.tree.nodes.get(node) else {
            return;
        };
        self.cascade(doc, node);
        let (header, r) = r.split_top(38.);
        let (head, size) = header.inset_xy(11., 0.).split_right(127.);
        mono(ui, head, &selector(n), t.accent_text);
        if let Some(g) = self.style_box.and_then(|i| tab.layout.boxes.get(i)) {
            let ratio = 100. / tab.prefs.zoom as f32;
            let dimensions = format!("{:.1} × {:.1}", g.bounds.w * ratio, g.bounds.h * ratio);
            ui.p.text_in(size, &text::MONO_SM, &dimensions, t.ink, 1.);
        }
        let r = self.grid.control(ui, id2(id, 0x6a71), tab, r);
        ui.push_clip(r, 0.);
        let step = if ui.touch { 34. } else { 26. };
        for (i, row) in content(ui, id, r, &mut self.scroll[STYLES], self.styles.len(), step) {
            let (name, value) = &self.styles[i];
            let (left, right) = declaration_columns(row);
            if name == "CSS" {
                ui.p.rect(row, 0., Paint::Solid(t.accent.fade(0.08)));
                mono(ui, left, name, t.ink);
                mono(ui, right, value, t.accent_text);
                continue;
            }
            let hit = ui.interact(id2(id, 100 + i as u64), row);
            if hit.hovered {
                ui.cursor = CursorKind::Hand;
                ui.p.rect(row, 0., Paint::Solid(t.accent.fade(0.06)));
                if !ui.touch {
                    let action = l.text("Скопировать", "Copy");
                    ui.show_tooltip(&format!("{action}  ·  {name}: {value}"), row);
                }
            }
            if hit.clicked && !ui.panning() {
                let _ = ui.clipboard.set_text(&format!("{name}: {value}"));
            }
            mono(ui, left, name, t.accent_text);
            let right = if value.starts_with('#')
                && let Some(color) = super::super::css::parse_color(value)
            {
                let (chip, rest) = right.split_left(18.);
                ui.p.rect_ex(
                    chip.center_box(12., 12.),
                    3.0.into(),
                    Paint::Solid(color),
                    1.,
                    t.ink.fade(0.17),
                );
                rest
            } else {
                right
            };
            mono(ui, right, value, t.ink);
        }
        ui.pop_clip();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;
    #[test]
    fn styles_keep_columns_separate_and_outline_the_live_selection() {
        let ui = Ui::new();
        for width in [220., 294., 320., 390., 392., 720.] {
            let row = Rect::new(43., 16., width, 34.);
            let (name, value) = declaration_columns(row);
            assert!(value.x - name.right() >= 11.99);
            assert!(name.x >= row.x && value.right() <= row.right() + 0.01);
            assert!(value.w >= name.w);
            if width >= 390. {
                assert!(ui.p.measure(&text::MONO_SM, "grid-template-columns") <= name.w);
            }
        }
        let mut doc = Document::html(
            "<main><div>first</div><section>second</section></main>",
            true,
        )
        .unwrap();
        let node = |tag: &str| doc.tree.nodes.iter().position(|n| n.tag == tag).unwrap();
        let div = node("div");
        let section = node("section");
        let mut tools = Inspector::default();
        tools.cascade(&doc, section);
        let cached = tools.style_box.unwrap();
        assert_eq!(tools.outline_box(&doc, section), Some(cached));
        assert_ne!(tools.outline_box(&doc, div), Some(cached));
        tools.cascade(&doc, section + 1);
        assert_eq!(tools.outline_box(&doc, section + 1), None);
        doc.tree.nodes[div].attrs.push(("hidden".into(), "".into()));
        doc.restyle(true);
        doc.prepare(doc.view).unwrap();
        let fresh = tools.outline_box(&doc, section).unwrap();
        assert_eq!(doc.boxes[fresh].node, section);
        assert_ne!(fresh, cached);
    }

    #[test]
    fn hidden_branches_are_skipped_and_css_resolves_variables_after_reflow() {
        let mut doc=Document::html("<style>main{--ink:#2dca67}.a{color:var(--ink)}</style><main><div class=a>First</div></main><aside>end</aside>",true).unwrap();
        let mut tools = Inspector::default();
        tools.tree(&doc);
        let tree = &doc.tree;
        let key = |tag: &str| tree.nodes.iter().find(|n| n.tag == tag).unwrap().key;
        let main = key("main");
        let div = key("div");
        let aside = key("aside");
        tools.toggle(main);
        tools.tree(&doc);
        let visible: Vec<_> = tools
            .dom
            .iter()
            .filter_map(|&(i, _)| {
                let k = tree.nodes[i].key;
                [main, div, aside].contains(&k).then_some(k)
            })
            .collect();
        assert_eq!(visible, vec![main, aside]);
        tools.toggle(main);
        tools.tree(&doc);
        let i = tree.index(div).unwrap();
        tools.cascade(&doc, i);
        assert!(
            tools
                .styles
                .iter()
                .any(|(k, v)| k == "color" && v == "#2dca67")
        );
        doc.tree.nodes[i].attrs.clear();
        doc.restyle(true);
        doc.prepare(doc.view).unwrap();
        tools.cascade(&doc, i);
        assert!(
            !tools
                .styles
                .iter()
                .any(|(k, v)| k == "color" && v == "#2dca67")
        );
    }
}
