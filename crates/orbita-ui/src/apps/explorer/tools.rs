//! A compact toolbar and a keyboard-operable command menu. Folder history
//! and selection use stable paths, independent of column count and sort order.
use super::*;
use crate::ui::MenuItem;
use orbita_abi::appearance::Language;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Sort {
    Name,
    Size,
    Kind,
}

fn extension(e: &DirEntry) -> &str {
    if e.is_dir {
        ""
    } else {
        e.name.rsplit_once('.').map_or("", |(_, s)| s)
    }
}

impl ExplorerApp {
    pub(super) fn sort_listing(&mut self) {
        // Both system ports already list by name, folders first.
        if self.order == Sort::Name && !self.descending {
            return;
        }
        self.entries.sort_unstable_by(|a, b| {
            b.is_dir.cmp(&a.is_dir).then_with(|| {
                let order = match self.order {
                    Sort::Name => a.name.cmp(&b.name),
                    Sort::Size => a.size.cmp(&b.size),
                    Sort::Kind => extension(a).cmp(extension(b)),
                }
                .then(a.name.cmp(&b.name));
                if self.descending {
                    order.reverse()
                } else {
                    order
                }
            })
        });
    }

    /// Reorder the cached listing in place and move thumbnail ownership
    /// along with it. There are no new directory reads when sorting.
    pub(super) fn rearrange(&mut self, order: Sort, descending: bool) {
        use alloc::collections::BTreeMap;
        let old: BTreeMap<_, _> = self
            .entries
            .iter()
            .enumerate()
            .map(|(i, e)| (e.name.clone(), i))
            .collect();
        self.order = order;
        self.descending = descending;
        if order == Sort::Name && !descending {
            self.entries
                .sort_unstable_by(|a, b| b.is_dir.cmp(&a.is_dir).then(a.name.cmp(&b.name)));
        } else {
            self.sort_listing();
        }
        let mut dest = alloc::vec![0;self.entries.len()];
        for (new, e) in self.entries.iter().enumerate() {
            dest[old[&e.name]] = new;
        }
        let index = |i: usize| dest.get(i).copied();
        self.selected = self.selected.and_then(index);
        self.anchor = self.anchor.and_then(index);
        self.picked = self.picked.iter().copied().filter_map(index).collect();
        self.thumbnails.reorder(&dest);
        self.reveal_selection = true;
        if self.selected.is_none() {
            self.scroll = 0.;
        }
    }

    pub(super) fn set_view(&mut self, view: View) {
        if self.view != view {
            self.scroll = 0.;
            self.reveal_selection = true;
            self.touch_start = None;
            self.view = view;
        }
        self.browsing = false;
    }

    pub(super) fn previous(&mut self, forward: bool, sys: &mut dyn SystemPort) {
        let (from, to) = if forward {
            (&mut self.forward, &mut self.back)
        } else {
            (&mut self.back, &mut self.forward)
        };
        if let Some(p) = from.pop() {
            to.push(core::mem::replace(&mut self.path, p));
            self.location = None;
            self.tag = None;
            self.scroll = 0.;
            self.select_one(None);
            self.reload(sys);
        }
    }

    pub(super) fn folder_title(&self, lang: Language) -> &str {
        if let Some(tag) = self.tag {
            return tag.title(lang);
        }
        match self.path.as_str() {
            "/" => lang.text("Корень", "Root"),
            "/home/user" => lang.text("Домашняя", "Home"),
            other => other.rsplit('/').next().unwrap_or(other),
        }
    }

    fn options(&self, lang: Language) -> Vec<MenuItem> {
        let item = |ru, en, icon| MenuItem::new(lang.text(ru, en), icon);
        alloc::vec![
            item("Плитки", "Icons", Some(Icon::IGrid)).checked(self.view == View::Grid),
            item("Список", "List", Some(Icon::IList)).checked(self.view == View::List),
            MenuItem::sep(),
            item("По имени", "Name", None).checked(self.order == Sort::Name),
            item("По типу", "Kind", None).checked(self.order == Sort::Kind),
            item("По размеру", "Size", None).checked(self.order == Sort::Size),
            item("По убыванию", "Descending", None).checked(self.descending),
            MenuItem::sep(),
            item("Новая папка", "New folder", Some(Icon::IPlus)),
            item("Новый файл", "New file", Some(Icon::IFile)),
            item("Обновить", "Refresh", Some(Icon::IRestore)).kbd("F5"),
            item("Открыть терминал", "Terminal here", Some(Icon::ITerminal)),
            MenuItem::sep(),
            item("Оформление", "Edit appearance", Some(Icon::IPalette)),
        ]
    }

    fn receive_tool(&mut self, cx: &mut AppCx) {
        let Some(row) = cx.ui.take_popup_result(cx.id("file-options")) else {
            return;
        };
        match row {
            0 => self.set_view(View::Grid),
            1 => self.set_view(View::List),
            3 => self.rearrange(Sort::Name, self.descending),
            4 => self.rearrange(Sort::Kind, self.descending),
            5 => self.rearrange(Sort::Size, self.descending),
            6 => self.rearrange(self.order, !self.descending),
            8..=11 => {
                self.context = Target::Background;
                self.context_action((row - 8, None), cx);
                self.browsing = false;
            }
            13 => cx.requests.push(Request::AppDesign(
                AppKind::Files,
                crate::apps::ShellDesign::Edit,
            )),
            _ => {}
        }
    }

    /// The phone reserves its toolbar line in the shell. Narrow desktop
    /// windows give the toolbar a separate line directly below the title.
    pub fn title_bar(&mut self, cx: &mut AppCx, area: Rect) {
        let d = cx.ui.views.files;
        self.below = !cx.ui.touch && d.short_tools(area.w, false);
        if self.below {
            return;
        }
        self.tools(cx, area, cx.ui.touch);
    }

    pub(super) fn tools(&mut self, cx: &mut AppCx, area: Rect, compact: bool) {
        use orbita_abi::shell_actions as sdk;
        let d = cx.ui.views.files;
        let t = cx.ui.theme;
        let lang = cx.settings.language;
        self.receive_tool(cx);
        if compact
            && (self.find.is_some()
                || self.location.is_some()
                || (cx.focused && (cx.ui.input.ctrl('l') || cx.ui.input.ctrl('f'))))
        {
            let (field, done) = area.split_right(42.);
            let close = cx
                .ui
                .icon_button(cx.id("close-query"), done, Icon::IClose, false)
                .clicked;
            let shown = self.find_bar(cx, field, false) || self.location_bar(cx, field);
            if close || (!shown && cx.ui.left_pressed() && area.contains(cx.ui.mouse)) {
                self.find = None;
                self.location = None;
                cx.ui.focus = None;
            }
            self.browsing = false;
            return;
        }
        let mut address = area;
        let mut x = area.x;
        let mut find_now = false;
        let slot_count = if compact {
            d.phone.iter().len()
        } else {
            d.tools.iter().len()
        };
        let step = if compact {
            d.touch
                .min(area.h)
                .min((area.w - 64.) / slot_count.saturating_sub(1).max(1) as f32)
                .max(20.)
        } else {
            32.
        };
        let flexible = (area.w - step * (slot_count - 1) as f32).max(1.);
        let mut tool = |key: &str| {
            if key == "location" {
                address = Rect::new(x + 3., area.y, (flexible - 6.).max(1.), area.h);
                x += flexible;
                return;
            }
            let r = Rect::new(x, area.y, step, area.h);
            x += step;
            let (icon, label, enabled, selected) = match key {
                "places" => (
                    Icon::IList,
                    lang.text("Обзор", "Browse"),
                    true,
                    self.browsing,
                ),
                "back" => (
                    Icon::IChevL,
                    lang.text("Назад", "Back"),
                    self.browsing || !self.back.is_empty() || (compact && self.path != "/"),
                    false,
                ),
                "forward" => (
                    Icon::IChevR,
                    lang.text("Вперёд", "Forward"),
                    !self.forward.is_empty(),
                    false,
                ),
                "parent" => (
                    Icon::IChevU,
                    lang.text("На уровень выше", "Parent folder"),
                    self.path != "/",
                    false,
                ),
                "search" => (
                    Icon::ISearch,
                    lang.text("Найти · Ctrl+F", "Find · Ctrl+F"),
                    true,
                    self.find.is_some(),
                ),
                "grid" => (
                    Icon::IGrid,
                    lang.text("Плитки", "Icons"),
                    true,
                    self.view == View::Grid,
                ),
                "list" => (
                    Icon::IList,
                    lang.text("Список", "List"),
                    true,
                    self.view == View::List,
                ),
                "sort" | "options" => (
                    Icon::ITune,
                    lang.text("Вид и действия", "View & actions"),
                    true,
                    false,
                ),
                _ => unreachable!(),
            };
            let id = id2(cx.id("tool"), crate::ui::id(key));
            let resp = if enabled {
                cx.ui.interact(id, r)
            } else {
                Default::default()
            };
            let a = cx.ui.anim(
                id2(id, 1),
                if selected {
                    1.
                } else if resp.hovered {
                    0.65
                } else {
                    0.
                },
                motion::FAST,
                Ease::Soft,
            );
            let side = if compact { 20. } else { 16. };
            let fill = if compact {
                r.center_box(36., 36.)
            } else {
                r.center_box(30., 30.)
            };
            cx.ui.p.rect(
                fill,
                if compact { 18. } else { radius::SM },
                Paint::Solid(t.accent_soft.fade(a)),
            );
            let ink = if compact {
                t.accent_text
            } else {
                t.ink_muted.mix(t.accent_text, a)
            };
            cx.ui.icon(
                icon,
                r.center_box(side, side),
                if enabled { ink } else { ink.fade(0.4) },
            );
            if resp.hovered && !cx.ui.touch {
                cx.ui.cursor = CursorKind::Hand;
                cx.ui.show_tooltip(label, r);
            }
            if !resp.clicked {
                return;
            }
            match key {
                "places" => {
                    self.browsing = !self.browsing;
                    self.location = None;
                    self.find = None;
                    cx.ui.focus = None;
                }
                "back" if self.browsing => self.browsing = false,
                "back" if self.back.is_empty() => self.go(&parent_path(&self.path), cx.sys),
                "back" | "forward" => self.previous(key == "forward", cx.sys),
                "parent" => self.go(&parent_path(&self.path), cx.sys),
                "search" => {
                    self.browsing = false;
                    find_now = true;
                }
                "grid" | "list" => self.set_view(if key == "grid" {
                    View::Grid
                } else {
                    View::List
                }),
                "sort" | "options" => {
                    let key = cx.id("file-options");
                    cx.ui.open_keyboard_popup(
                        key,
                        Vec2::new(r.right() - 246., r.bottom() + 6.),
                        246.,
                        self.options(lang),
                    );
                }
                _ => {}
            }
        };
        if compact {
            for i in d.phone.iter() {
                tool(sdk::FILES_PHONE[i]);
            }
        } else {
            for i in d.tools.iter() {
                tool(sdk::FILES_TOOLS[i]);
            }
        }
        let field = if compact && find_now {
            cx.ui.p.rect(area, 0., Paint::Solid(d.surface.color(t)));
            area.split_right(42.).0
        } else {
            address
        };
        if self.find_bar(cx, field, find_now) || self.location_bar(cx, field) {
            self.browsing = false;
            return;
        }
        if compact {
            let label = if self.browsing {
                lang.text("Обзор", "Browse")
            } else {
                self.folder_title(lang)
            };
            cx.ui.p.text_in(address, &text::TITLE_SM, label, t.ink, 0.5);
            if cx.ui.interact(cx.id("place-title"), address).clicked {
                self.browsing = false;
                self.begin_location(cx);
            }
        } else {
            self.crumbs(cx, address);
        }
    }

    fn crumbs(&mut self, cx: &mut AppCx, cr: Rect) {
        let t = cx.ui.theme;
        let lang = cx.settings.language;
        cx.ui.p.rect(cr, radius::SM, Paint::Solid(t.stroke_subtle));
        let icon = Rect::new(cr.x + 5., cr.y, 26., cr.h);
        cx.ui
            .icon(Icon::IHome, icon.center_box(14., 14.), t.ink_muted);
        if cx.ui.interact(cx.id("go-home"), icon).clicked {
            self.go("/home/user", cx.sys);
            return;
        }
        let box_rect = Rect::new(cr.x + 31., cr.y, cr.w - 34., cr.h);
        cx.ui.push_clip(box_rect, 0.);
        let mut end = cr.right() - 4.;

        let mut prefix = self.path.as_str();
        let mut target = None;
        // Lay out the deepest directory first. Retain a clickable trailing
        // area even if the whole path cannot fit in this viewport.
        let style = text::LABEL_13;
        let mut total = 0.;
        while let Some((parent, part)) = prefix.rsplit_once('/') {
            let label = if prefix == "/home/user" {
                lang.text("Домашняя", "Home")
            } else {
                part
            };
            total += cx.ui.p.measure(&style, label) + 26.;
            if total >= box_rect.w || parent.is_empty() {
                break;
            }
            prefix = parent;
        }
        end = end.min(box_rect.x + total - 16.);
        let blank = Rect::new(end, cr.y, cr.right() - end, cr.h);
        if cx.ui.interact(cx.id("crumb-empty"), blank).clicked {
            self.begin_location(cx);
        }
        prefix = &self.path;
        while end > box_rect.x + 6. {
            let Some((parent, part)) = prefix.rsplit_once('/') else {
                break;
            };
            let label = if prefix == "/home/user" {
                lang.text("Домашняя", "Home")
            } else {
                part
            };
            let width = (cx.ui.p.measure(&style, label) + 10.).min(end - box_rect.x);
            let r = Rect::new(end - width, cr.y + 2., width, cr.h - 4.);
            let id = id2(cx.id("crumb"), prefix.len() as u64);
            let resp = cx.ui.interact(id, r);
            let h = cx.ui.hover_t(id, resp.hovered);
            cx.ui
                .p
                .rect(r, radius::XS, Paint::Solid(t.accent_soft.fade(h)));
            cx.ui.p.text_in(
                r,
                &style,
                label,
                if prefix == self.path {
                    t.ink
                } else {
                    t.ink_muted
                },
                0.5,
            );
            if resp.clicked {
                target = Some(String::from(prefix));
            }
            let left = r.x;
            if parent.is_empty() {
                break;
            }
            cx.ui.icon(
                Icon::IChevR,
                Rect::new(left - 15., cr.center().y - 7., 14., 14.),
                t.ink_faint,
            );
            end = left - 16.;
            prefix = parent;
        }
        cx.ui.pop_clip();
        if let Some(p) = target {
            self.go(&p, cx.sys);
        }
    }
}
