//! User choices live above the installed v1 HTML. Both the phone sheets and
//! the desktop center use these permissions, including after a hot reload.
use super::*;
use orbita_abi::shell_actions as actions;
mod editor;
mod model;

use model::Layout;

const GROUPS: usize = actions::CENTER_EDITOR.len();
const CONTROLS: usize = 0;
const BUTTONS: usize = 1;
const LEVELS: usize = 2;
const QUICK: usize = 3;
const NOTICES: usize = 4;
const AIRPLANE: usize = 8;
const COMPACT: usize = 3;
const PATH: &str = "/home/user/.orbita-center";
const LIMIT: usize = 128;

fn registry(group: usize) -> &'static [&'static str] {
    match group {
        CONTROLS => &actions::PHONE_CONTROLS,
        BUTTONS => &actions::PHONE_BUTTONS,
        LEVELS => &actions::PHONE_LEVELS,
        QUICK => &actions::QUICK,
        NOTICES => &actions::NOTICE_OPTIONS,
        _ => &[],
    }
}

#[derive(Clone, Copy)]
pub(super) struct Notices {
    pub preview: bool,
    pub time: bool,
    pub badges: bool,
    pub compact: bool,
}

impl Notices {
    pub fn title<'a>(self, n: &'a Notice, l: Language) -> &'a str {
        if self.preview {
            &n.title
        } else {
            n.sender.map_or(l.text("Уведомление", "Notification"), |k| {
                k.title_in(l)
            })
        }
    }
    pub fn message<'a>(self, n: &'a Notice, l: Language) -> &'a str {
        if self.preview {
            &n.text
        } else {
            l.text("Содержимое скрыто", "Content hidden")
        }
    }
}

pub(super) struct CenterLayout {
    original: Layout,
    current: Layout,
    pub editor: Option<editor::Editor>,
}

impl CenterLayout {
    pub fn load(s: &mut skin::Skin, sys: &mut dyn SystemPort) -> Self {
        let original = Layout::new(s);
        let current = sys
            .read_limited(PATH, LIMIT)
            .and_then(|b| original.decode(&b, &s.center_editor))
            .unwrap_or_else(|| original.clone());
        current.install(s);
        Self {
            original,
            current,
            editor: None,
        }
    }
    pub fn notices(&self) -> Notices {
        let mut flags = [true, true, true, false];
        for row in &self.current.0[NOTICES] {
            flags[row.id] = row.enabled;
        }
        Notices {
            preview: flags[0],
            time: flags[1],
            badges: flags[2],
            compact: flags[COMPACT],
        }
    }
}

impl Desktop {
    pub(super) fn center_can_edit(&self, notifications: bool) -> bool {
        self.skin.center_editor.iter().any(|&group| {
            !self.center_layout.current.0[group].is_empty()
                && if self.phone.is_some() {
                    if notifications {
                        group == NOTICES
                    } else {
                        group < QUICK
                    }
                } else {
                    group == QUICK || group == NOTICES
                }
        })
    }

    /// Present the control editor over the relevant sheet if the active
    /// layout exposes it. A draft can be discarded without changing the panel.
    pub fn customize_center(&mut self, notifications: bool) -> bool {
        if !self.center_can_edit(notifications) {
            return false;
        }
        self.show_center(!notifications);
        self.edit_center(notifications);
        true
    }

    pub(super) fn edit_center(&mut self, notifications: bool) {
        if !self.center_can_edit(notifications) {
            return;
        }
        let groups: Vec<_> = self
            .skin
            .center_editor
            .iter()
            .copied()
            .filter(|&g| {
                !self.center_layout.current.0[g].is_empty()
                    && if self.phone.is_some() {
                        g != QUICK
                    } else {
                        g >= QUICK
                    }
            })
            .collect();
        self.notice_drag = None;
        self.ui.popup = None;
        self.ui.active = None;
        self.center_layout.editor = Some(editor::Editor::new(
            self.center_layout.current.clone(),
            groups,
            notifications,
            self.ui.now,
        ));
        self.ui.anims.mark_active();
    }

    fn save_center(&mut self, next: Layout) -> Result<(), String> {
        let bytes = next.bytes(&self.center_layout.original);
        self.sys.write_file(PATH, &bytes)?;
        next.install(&mut self.skin);
        self.center_layout.current = next;
        self.notice_scroll = 0.;
        self.notice_drag = None;
        if let Some(p) = &mut self.phone {
            p.control_scroll = 0.;
        }
        self.ui.anims.mark_active();
        Ok(())
    }

    fn configure_center(&mut self, args: &str) -> Result<String, String> {
        let words: Vec<_> = args.split_ascii_whitespace().collect();
        let choices = &self.skin.center_editor;
        let parse = |name: &str| {
            actions::CENTER_EDITOR
                .iter()
                .position(|&key| key == name)
                .filter(|g| choices.contains(g) && !self.center_layout.current.0[*g].is_empty())
                .ok_or("unknown or unavailable center section")
        };
        let mut next = self.center_layout.current.clone();
        let group=match words.as_slice() {
            ["edit"]|["edit","notices"]=>{
                let notices=words.len()==2;
                if !self.center_can_edit(notices){return Err("editor unavailable in this layout".into())}
                self.show_center(!notices);
                self.edit_center(notices);
                return Ok("center edit".into())
            }
            ["reset"]=>{
                self.save_center(self.center_layout.original.clone())?;
                return Ok("center reset".into())
            }
            ["reset",name]=>{
                let group=parse(name)?;
                next.0[group]=self.center_layout.original.0[group].clone();
                self.save_center(next)?;
                group
            }
            ["list",name]=>parse(name)?,
            ["set",name,values @ ..]=>{
                let group=parse(name)?;
                if !next.set(group,values){return Err("unknown action, duplicate or invalid count".into())}
                self.save_center(next)?;
                group
            }
            _=>return Err("center controls|notifications|close|edit [notices]|list SECTION|set SECTION [ACTION...]|reset [SECTION]".into())
        };
        let names: Vec<_> = self.center_layout.current.0[group]
            .iter()
            .filter(|r| r.enabled)
            .map(|r| registry(group)[r.id])
            .collect();
        Ok(
            format!("{} {}", actions::CENTER_EDITOR[group], names.join(" "))
                .trim_end()
                .into(),
        )
    }

    pub(super) fn center_command(&mut self, owner: Option<u64>, args: &str) {
        let result = self.configure_center(args);
        if let Some(w) = self
            .windows
            .iter_mut()
            .find(|w| Some(win_key(w.id, 0)) == owner)
            && let App::Terminal(t) = &mut w.app
        {
            let ok = result.is_ok();
            t.command_result(result.unwrap_or_else(|e| e), ok);
        } else if result.is_err() || args.starts_with("list") {
            let status = if result.is_err() { Status::Warning } else { Status::Info };
            self.notify(Notice::new(
                self.settings.language.text("Центр управления", "Control Center"),
                &result.unwrap_or_else(|e| e),
                status,
            ));
        }
    }
}
#[cfg(test)]
mod tests;
