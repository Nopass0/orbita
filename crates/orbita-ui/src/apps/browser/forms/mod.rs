//! Native form controls. Edits belong to the current tab, keyed by DOM node.
//! A click may schedule a cancelable script event; only its native default
//! action is retained across slices. Script cannot provide a default action.
mod context;
mod draw;
mod keyboard;
mod pointer;
pub(super) use pointer::available as pointer_available;
pub(super) use keyboard::Action as KeyboardAction;
mod submit;
#[cfg(test)]
mod tests;
use super::{
    SystemPort, Tab,
    dom::{Node, Tree},
    location,
    script::{DefaultAction, Event},
};
use crate::{geom::Rect, gfx::Paint, tokens::text, ui::TextEdit};
use alloc::{collections::BTreeMap, string::String, vec::Vec};

const MAX_VALUE: usize = 16_384;
const MAX_FIELDS: usize = 256;
const MAX_OPTIONS: usize = 96;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Status {
    Required,
    Invalid,
    Unsupported,
    Password,
    TooLong,
    Link,
    Offline,
}

struct Control {
    edit: TextEdit,
    checked: bool,
}
#[derive(Default)]
pub(super) struct Forms {
    controls: BTreeMap<u32, Control>,
    pub events: Vec<Event>,
    keyboard: keyboard::Keyboard,
    pub focus: Option<usize>,
    pub hover: Option<usize>,
    /// Topmost hit for native controls, including the release frame on
    /// touch screens. CSS :hover only follows a finger while pressed.
    pub(super) pointer_target: Option<usize>,
    pub active: Option<usize>,
    pub next_focus: Option<(u32, bool)>,
    pub status: Option<Status>,
    changed: Option<u32>,
    pointer: pointer::State,
    context: context::State,
}

fn value(s: &str) -> String {
    s[..s.floor_char_boundary(MAX_VALUE.min(s.len()))].into()
}
fn options(tree: &Tree, i: usize) -> impl Iterator<Item = (bool, String, String)> {
    (i + 1..tree.nodes[i].end)
        .filter(|&j| tree.nodes[j].tag == "option" && !tree.nodes[j].has("disabled"))
        .take(MAX_OPTIONS)
        .map(|j| {
            let n = &tree.nodes[j];
            let label = value(n.attr("label").unwrap_or(&tree.contents(j)));
            let v = value(n.attr("value").unwrap_or(&label));
            (n.has("selected"), label, v)
        })
}
fn initial(tree: &Tree, i: usize) -> String {
    let n = &tree.nodes[i];
    if n.tag == "select" {
        let mut list = options(tree, i);
        let Some(first) = list.next() else {
            return String::new();
        };
        return if first.0 {
            first.2
        } else {
            list.find(|o| o.0).unwrap_or(first).2
        };
    }
    let fallback = if n.tag == "textarea" {
        n.text.as_str()
    } else if matches!(n.get("type"), "checkbox" | "radio") {
        "on"
    } else {
        ""
    };
    value(n.attr("value").unwrap_or(fallback))
}
fn ancestor(tree: &Tree, mut i: usize, tag: &str) -> Option<usize> {
    let scope = tree.nodes[i].scope;
    while i > 0 && tree.nodes[i].scope == scope {
        let n = &tree.nodes[i];
        if n.tag == tag {
            return Some(i);
        }
        i = tree.selector_parent(i);
    }
    None
}
fn control(n: &Node) -> bool {
    matches!(n.tag.as_str(), "input" | "select" | "textarea")
}

impl Forms {
    pub fn replace(&mut self, tree: &Tree) {
        // Replacing a composed render tree can move a focused field to a
        // different index without changing its identity or selection.
        self.focus = self.keyboard.remap(tree);
        if self.focus.is_none() {
            self.remember(None);
        }
        self.hover = None;
        self.pointer_target = None;
        self.active = None;
        self.pointer.reconcile(tree);
        self.controls
            .retain(|&key, _| tree.index(key).is_some_and(|i| control(&tree.nodes[i])));
    }

    pub fn write(&mut self, tree: &Tree, key: u32, v: &str, checked: bool) {
        let Some(i) = tree.index(key) else {
            return;
        };
        if !control(&tree.nodes[i]) {
            return;
        }
        if let Some(c) = self.edit(tree, i) {
            if c.edit.text != v {
                c.edit.set(v);
            }
            c.checked = checked;
        }
    }

    fn edit(&mut self, tree: &Tree, i: usize) -> Option<&mut Control> {
        let n = &tree.nodes[i];
        if !self.controls.contains_key(&n.key) && self.controls.len() >= MAX_FIELDS {
            return None;
        }
        Some(self.controls.entry(n.key).or_insert_with(|| Control {
            edit: TextEdit::new(&initial(tree, i)),
            checked: n.has("checked"),
        }))
    }
    fn value(&self, tree: &Tree, i: usize) -> String {
        self.controls
            .get(&tree.nodes[i].key)
            .map(|c| c.edit.text.clone())
            .unwrap_or_else(|| initial(tree, i))
    }
    fn checked(&self, n: &Node) -> bool {
        self.controls
            .get(&n.key)
            .map_or_else(|| n.has("checked"), |c| c.checked)
    }
    fn submit(&mut self, tree: &Tree, i: usize, button: bool) {
        let Some(j) = ancestor(tree, i, "form") else {
            return;
        };
        let form = tree.nodes[j].key;
        self.events.push(Event {
            kind: "submit",
            target: form,
            action: DefaultAction::Submit {
                form,
                submitter: if button { tree.nodes[i].key } else { 0 },
            },
            ..Default::default()
        });
    }
    fn update(&mut self, key: u32, commit: bool) {
        let Some(c) = self.controls.get(&key) else {
            return;
        };
        self.status = None;
        self.events.push(Event {
            kind: "input",
            target: key,
            value: Some(c.edit.text.clone()),
            checked: Some(c.checked),
            ..Default::default()
        });
        self.changed = Some(key);
        if commit {
            self.commit(key);
        }
    }
    fn commit(&mut self, key: u32) {
        if self.changed == Some(key) {
            self.events.push(Event {
                kind: "change",
                target: key,
                ..Default::default()
            });
            self.changed = None;
        }
    }
    fn toggle(&mut self, tree: &Tree, i: usize) {
        let n = &tree.nodes[i];
        let checked = !self.checked(n);
        if n.get("type").eq_ignore_ascii_case("radio") {
            if !checked {
                return;
            }
            let form = ancestor(tree, i, "form");
            for (j, other) in tree.nodes.iter().enumerate() {
                if i != j
                    && other.scope == n.scope
                    && other.get("type") == "radio"
                    && other.get("name") == n.get("name")
                    && ancestor(tree, j, "form") == form
                    && self.checked(other)
                    && let Some(c) = self.edit(tree, j)
                {
                    c.checked = false;
                    self.events.push(Event {
                        kind: "input",
                        target: other.key,
                        checked: Some(false),
                        ..Default::default()
                    });
                }
            }
        }
        if let Some(c) = self.edit(tree, i) {
            c.checked = checked;
            self.update(n.key, true);
        }
    }

    pub fn message(&self, ui: &mut crate::ui::Ui, pane: Rect, l: orbita_abi::appearance::Language) {
        let Some(s) = self.status else {
            return;
        };
        let label = match s {
            Status::Required => {
                l.text("Заполните обязательные поля", "Fill in all required fields")
            }
            Status::Invalid => l.text("Проверьте введённые данные", "Check your input"),
            Status::Unsupported => l.text(
                "Способ отправки не поддерживается",
                "Form method unsupported",
            ),
            Status::Password => l.text(
                "Для паролей нужен POST через HTTPS",
                "Passwords require HTTPS POST",
            ),
            Status::TooLong => l.text("Слишком много данных формы", "Form data too long"),
            Status::Link => l.text("Ссылка недоступна", "Link unavailable"),
            Status::Offline => l.text("Для отправки нужен тот же сайт", "Same-site form required"),
        };
        let bar = pane.inset(10.).split_bottom(35.).1;
        let r = bar.center_box(bar.w.min(334.), bar.h);
        ui.p.rect(r, 17., Paint::Solid(ui.theme.surface_raised));
        ui.p.stroke_rect(r, 17., 1., ui.theme.stroke_subtle);
        ui.p.text_in(
            r.inset_xy(8., 0.),
            &text::LABEL_SM,
            label,
            ui.theme.ink,
            0.5,
        );
    }
}

impl Tab {
    pub(super) fn dispatch(&mut self, sys: &mut dyn SystemPort) {
        let mut q = core::mem::take(&mut self.forms.events);
        for _ in 0..4 {
            for event in q.drain(..) {
                // Only native pointer / keyboard activations can cross
                // into a waiting app. Handle these outside JS dispatch.
                if self.visit.is_some() && self.activate_android(&event) {
                    return;
                }
                if self.session.enabled {
                    self.session.push(event);
                } else if self.default_action(event.action, sys) {
                    return;
                }
            }
            if self.forms.events.is_empty() {
                break;
            }
            q = core::mem::take(&mut self.forms.events);
        }
    }

    pub(super) fn default_action(
        &mut self,
        action: DefaultAction,
        sys: &mut dyn SystemPort,
    ) -> bool {
        let t = &self.document.tree;
        match action {
            DefaultAction::None => {}
            DefaultAction::Keyboard { target, kind } => {
                if self.panel == super::Panel::Page && !self.session.hidden {
                    self.forms.accepted(t, target, kind);
                }
            }
            DefaultAction::Click(key) | DefaultAction::Link(key, _) => {
                let Some(mut i) = t.index(key) else {
                    return false;
                };
                while i > 0 {
                    let n = &t.nodes[i];
                    if n.has("disabled") {
                        break;
                    }
                    match n.tag.as_str() {
                        "a" if n.has("href") => {
                            let href = n.get("href").trim();
                            if orbita_web::Address::parse(self.url()).is_some() {
                                if let Ok(url) = location::follow(&t.base(self.url()), href)
                                    .and_then(|v| location::with_anchor(v, href))
                                {
                                    if self.owns_library
                                        && matches!(action, DefaultAction::Click(_))
                                        && super::download::candidate(
                                            self.url(),
                                            href,
                                            &url,
                                            n.has("download"),
                                        )
                                    {
                                        return self.enqueue_file(url, sys);
                                    }
                                    let destination = match action {
                                        DefaultAction::Link(_, mode) => Some(mode.destination()),
                                        _ if n
                                            .get("target")
                                            .trim()
                                            .eq_ignore_ascii_case("_blank") =>
                                        {
                                            Some(super::tabs::links::Destination::Foreground)
                                        }
                                        _ => None,
                                    };
                                    if let Some(destination) = destination {
                                        return self.child(url, destination);
                                    }
                                    self.navigate(&url, sys);
                                    return true;
                                }
                                self.forms.status = Some(Status::Link);
                            } else if let Some(fragment) = href.strip_prefix('#') {
                                if fragment.is_empty() {
                                    self.scroll = 0.;
                                } else if let Some(i) = t.nodes.iter().position(|n| {
                                    n.scope == 0
                                        && (n.get("id") == fragment || n.get("name") == fragment)
                                }) {
                                    self.scroll = self
                                        .layout
                                        .position(&self.document, i)
                                        .unwrap_or(self.scroll);
                                }
                            } else if let Ok(url) = location::follow(self.url(), href) {
                                self.navigate(&url, sys);
                                return true;
                            } else {
                                self.forms.status = Some(Status::Link);
                            }
                            break;
                        }
                        _ if matches!(action, DefaultAction::Link(_, _)) => {}
                        "summary" | "details" => {
                            if let Some((target, open)) = self.document.tree.toggle_details(i) {
                                self.document.invalidate_media();
                                self.forms.events.push(Event {
                                    kind: "toggle",
                                    target,
                                    checked: Some(open),
                                    ..Default::default()
                                });
                            }
                            break;
                        }
                        "button" | "input" => {
                            let kind = n.get("type").to_ascii_lowercase();
                            if kind == "submit" || (n.tag == "button" && kind.is_empty()) {
                                self.forms.submit(t, i, true);
                            } else if kind == "reset" {
                                if let Some(f) = ancestor(t, i, "form") {
                                    for node in &t.nodes[f + 1..t.nodes[f].end] {
                                        if node.scope == t.nodes[f].scope {
                                            self.forms.controls.remove(&node.key);
                                        }
                                    }
                                }
                            } else if matches!(kind.as_str(), "checkbox" | "radio") {
                                self.forms.toggle(t, i);
                            }
                            break;
                        }
                        "label" => {
                            let target = if let Some(id) = n.attr("for") {
                                t.nodes.iter().position(|target| {
                                    target.scope == n.scope && target.get("id") == id
                                })
                            } else {
                                (i + 1..n.end)
                                    .find(|&j| t.nodes[j].scope == n.scope && control(&t.nodes[j]))
                            };
                            if let Some(j) = target.filter(|&j| !t.nodes[j].has("disabled")) {
                                let n = &t.nodes[j];
                                if matches!(n.get("type"), "checkbox" | "radio") {
                                    self.forms.toggle(t, j);
                                } else {
                                    self.forms.next_focus = Some((n.key, false));
                                }
                            }
                            break;
                        }
                        _ => i = n.parent,
                    }
                }
            }
            DefaultAction::Submit { form, submitter } => {
                if let Some(i) = t.index(form).filter(|&i| t.nodes[i].tag == "form") {
                    match self.forms.destination(t, i, submitter, self.url()) {
                        Ok((url, post)) => {
                            self.submit_form(url, post, sys);
                            return true;
                        }
                        Err(e) => self.forms.status = Some(e),
                    }
                }
            }
        }
        false
    }
}
