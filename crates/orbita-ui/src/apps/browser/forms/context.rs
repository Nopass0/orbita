//! Native link and image actions. The shell owns the popup, and the
//! original visible node and its destinations are checked again on use.
use super::super::tabs::links::Destination;
use super::{Forms, Tab, ancestor, location};
use crate::{
    apps::AppCx,
    geom::{Rect, Vec2},
    icons::Icon,
    input::MouseButtons,
    ui::{MenuItem, Ui, id2},
};
use alloc::{boxed::Box, string::String};
use orbita_web::Address;

#[derive(Default)]
pub(super) struct State {
    hold: Option<(u32, Vec2, f64)>,
    open: Option<Box<(Vec2, Target)>>,
}

#[derive(PartialEq)]
struct Target {
    key: u32,
    link: Option<String>,
    image: Option<String>,
    alt: Option<String>,
}

enum Action {
    OpenLink,
    CopyLink,
    OpenImage,
    CopyImageAddress,
    CopyDescription,
}

impl Target {
    fn at(tab: &Tab, pane: Rect, at: Vec2) -> Option<Self> {
        let doc = &tab.document;
        let tree = &doc.tree;
        if !pane.contains(at) || doc.boxes.is_empty() || doc.boxes.len() != tab.layout.boxes.len() {
            return None;
        }
        let delta = Vec2::new(pane.x, pane.y - tab.visible_scroll);
        let (i, _) = Forms::inspect_target(
            &tab.layout,
            doc,
            &tab.motion,
            at.sub(delta),
            tab.visible_scroll,
        )?;
        let node = &tree.nodes[i];
        if node.scope != 0 || node.has("disabled") {
            return None;
        }
        let page = Address::parse(tab.url())?;
        let allowed = |s: &String| {
            Address::parse(s).is_some_and(|address| !page.secure() || address.secure())
        };
        let link = ancestor(tree, i, "a")
            .and_then(|a| tree.nodes[a].attr("href"))
            .and_then(|href| {
                let href = href.trim();
                location::follow(&tree.base(tab.url()), href)
                    .and_then(|url| location::with_anchor(url, href))
                    .ok()
            })
            .filter(allowed);
        let (image, alt) = if node.tag == "img" {
            let image = tab
                .resources
                .displayed_image_url(node.key)
                .map(String::from)
                .filter(allowed);
            let alt = node
                .attr("alt")
                .filter(|s| !s.trim().is_empty() && s.len() <= super::MAX_VALUE)
                .map(String::from);
            (image, alt)
        } else {
            (None, None)
        };
        if link.is_none() && image.is_none() && alt.is_none() {
            return None;
        }
        Some(Self {
            key: node.key,
            link,
            image,
            alt,
        })
    }

    fn actions(&self) -> impl Iterator<Item = Action> {
        [
            self.link.is_some().then_some(Action::OpenLink),
            self.link.is_some().then_some(Action::CopyLink),
            self.image.is_some().then_some(Action::OpenImage),
            self.image.is_some().then_some(Action::CopyImageAddress),
            self.alt.is_some().then_some(Action::CopyDescription),
        ]
        .into_iter()
        .flatten()
    }
}

impl State {
    fn trigger(&mut self, ui: &mut Ui, key: Option<u32>) -> Option<Vec2> {
        if !ui.touch {
            self.hold = None;
            return ui.right_pressed().then_some(ui.mouse);
        }
        if !ui.input.buttons.has(MouseButtons::LEFT) || ui.panning() {
            self.hold = None;
            return None;
        }
        if ui.left_pressed() {
            self.hold = key.map(|id| (id, ui.mouse, ui.now));
        }
        let (id, at, start) = self.hold?;
        if Some(id) != key
            || ui.mouse.sub(at).length() > 9.
            || ui.input.active_touches().nth(1).is_some()
        {
            // A horizontal drag across a wide link may never claim the
            // vertical scroller. Its release must not navigate either.
            ui.active = None;
            self.hold = None;
            return None;
        }
        if ui.now - start < 0.48 {
            ui.anims.mark_active();
            return None;
        }
        self.hold = None;
        Some(at)
    }
}

impl Tab {
    /// Called by the full browser UI. Embedded WebViews have no system menu.
    pub(in crate::apps::browser) fn content_menu(&mut self, cx: &mut AppCx, pane: Rect) {
        let owner = id2(id2(cx.id("browser-content-menu"), self.slot), self.epoch);
        let ui = &mut cx.ui;
        let selected = ui.take_popup_result(owner);
        if !cx.focused
            || self.session.hidden
            || self.pending.is_some()
            || self.problem.is_some()
            || self.awaiting_page()
        {
            self.forms.context = State::default();
            return;
        }
        let pane = pane.split_top(if self.find.is_some() { 24. } else { 0. }).1;
        if let Some(index) = selected {
            let Some(open) = self.forms.context.open.take() else {
                return;
            };
            let (at, original) = *open;
            let Some(current) = Target::at(self, pane, at).filter(|target| *target == original)
            else {
                return;
            };
            let Some(action) = current.actions().nth(index) else {
                return;
            };
            let data = match action {
                Action::OpenLink | Action::CopyLink => current.link,
                Action::OpenImage | Action::CopyImageAddress => current.image,
                Action::CopyDescription => current.alt,
            };
            if let Some(value) = data {
                if matches!(action, Action::OpenLink | Action::OpenImage) {
                    self.child(value, Destination::Foreground);
                } else {
                    let _ = ui.clipboard.set_text(&value);
                }
            }
            return;
        }
        if !ui.popup_open_for(owner) {
            self.forms.context.open = None;
        }
        if ui.popup.is_some() || !ui.hovering(pane) {
            self.forms.context.hold = None;
            return;
        }
        if !ui.touch && !ui.right_pressed()
            || ui.touch && !ui.left_pressed() && self.forms.context.hold.is_none()
        {
            return;
        }
        let tree = &self.document.tree;
        let key = self.forms.pointer_target.and_then(|i| {
            tree.nodes
                .get(i)
                .filter(|n| n.tag == "img" || ancestor(tree, i, "a").is_some())
                .map(|n| n.key)
        });
        let Some(at) = self.forms.context.trigger(ui, key) else {
            return;
        };
        let Some(target) = Target::at(self, pane, at) else {
            return;
        };
        let lang = self.language;
        let items = target
            .actions()
            .map(|action| {
                let (label, icon) = match action {
                    Action::OpenLink => (
                        lang.text("Ссылка в новой вкладке", "Open link in new tab"),
                        Icon::ITabs,
                    ),
                    Action::CopyLink => (lang.text("Копировать ссылку", "Copy link"), Icon::ILink),
                    Action::OpenImage => (
                        lang.text("Изображение в новой вкладке", "Open image in new tab"),
                        Icon::IImage,
                    ),
                    Action::CopyImageAddress => (
                        lang.text("Копировать адрес изображения", "Copy image address"),
                        Icon::ICopy,
                    ),
                    Action::CopyDescription => (
                        lang.text("Копировать описание", "Copy image description"),
                        Icon::IInfo,
                    ),
                };
                MenuItem::new(label, Some(icon))
            })
            .collect();
        self.forms.context.open = Some(Box::new((at, target)));
        self.forms.active = None;
        self.forms.cancel_pointer(ui);
        ui.active = None;
        ui.hide_keyboard = true;
        let width = ui.screen().w.min(306.);
        ui.open_keyboard_popup(owner, at, width, items);
    }
}
