//! A single modal root and at most one embedded, non-interactive page.
//! Handles and coordinates exist only in this process.
use super::{
    CHILD, Call, Control, Form, Kind, MAX_TURNS, Page, ROOT, Vec, WM_COMMAND, WM_INITDIALOG,
};
use crate::{DialogIcon, Error, Message, Result, dialog::wide, memory::Memory};
use Error::Service as Invalid;

struct Open {
    handle: u64,
    page: Page,
    visible: bool,
}

impl Open {
    fn item(&self, key: u64) -> Result<usize> {
        let index = usize::try_from(key.checked_sub(self.handle + 1).ok_or(Invalid)?)
            .map_err(|_| Invalid)?;
        if index >= self.page.controls.len() {
            return Err(Invalid);
        }
        Ok(index)
    }

    fn handle_for(&self, id: u32) -> Option<u64> {
        self.page
            .controls
            .iter()
            .position(|c| c.id == id)
            .map(|i| self.handle + i as u64 + 1)
    }
}

fn button(c: &Control) -> bool {
    c.kind == Kind::Button
        && c.visible
        && c.enabled
        && c.width > 0
        && c.height > 0
        && (1..=3).contains(&c.id)
        && !c.text.trim().is_empty()
}

pub(crate) enum Completion {
    Modal,
    Child(u64),
    Send,
}

pub(crate) struct Invoke {
    pub address: u64,
    pub args: [u64; 4],
    pub end: Completion,
}

pub(crate) enum Reply {
    Value(u64),
    Invoke(Invoke),
    Wait(Message),
}

#[derive(Default)]
pub(crate) struct State {
    image: u64,
    templates: Vec<Page>,
    root: Option<Open>,
    child: Option<Open>,
    procedure: u64,
    result: Option<u64>,
    turn: u16,
    generation: u16,
    waiting: bool,
}

impl State {
    pub(crate) fn new(image: u64, templates: Vec<Page>) -> Self {
        Self {
            image,
            templates,
            ..Self::default()
        }
    }

    fn root(&self) -> Result<&Open> {
        self.root.as_ref().ok_or(Invalid)
    }

    fn open(&mut self, child: bool, args: [u64; 4], param: u64) -> Result<Reply> {
        let [module, id, parent, address] = args;
        if module != self.image || param != 0 || address == 0 || self.result.is_some() {
            return Err(Invalid);
        }
        let page = self
            .templates
            .iter()
            .find(|p| p.child == child && u64::from(p.id) == id)
            .ok_or(Invalid)?;
        let (handle, end) = if child {
            if parent != self.root()?.handle || self.child.is_some() {
                return Err(Invalid);
            }
            if self.generation > MAX_TURNS {
                return Err(Error::Limit);
            }
            self.generation += 1;
            let handle = CHILD + u64::from(self.generation) * 64;
            self.child = Some(Open {
                handle,
                page: page.clone(),
                visible: false,
            });
            (handle, Completion::Child(handle))
        } else {
            if parent != 0 || self.root.is_some() {
                return Err(Invalid);
            }
            self.root = Some(Open {
                handle: ROOT,
                page: page.clone(),
                visible: true,
            });
            self.procedure = address;
            (ROOT, Completion::Modal)
        };
        Ok(Reply::Invoke(Invoke {
            address,
            args: [handle, WM_INITDIALOG, 0, param],
            end,
        }))
    }

    pub(crate) fn command(&mut self, turn: u16, id: u16) -> Result<Invoke> {
        let root = self.root()?;
        let key = root.handle_for(u32::from(id)).ok_or(Invalid)?;
        if !self.waiting || turn != self.turn || !button(&root.page.controls[root.item(key)?]) {
            return Err(Invalid);
        }
        self.waiting = false;
        Ok(Invoke {
            address: self.procedure,
            args: [ROOT, WM_COMMAND, u64::from(id), key],
            end: Completion::Modal,
        })
    }

    pub(crate) fn complete(&mut self, end: Completion, value: u64) -> Result<Reply> {
        match end {
            Completion::Child(handle) => return Ok(Reply::Value(handle)),
            Completion::Send => return Ok(Reply::Value(value)),
            Completion::Modal => {}
        }
        if let Some(result) = self.result {
            return Ok(Reply::Value(result));
        }
        if self.turn >= MAX_TURNS {
            return Err(Error::Limit);
        }
        let root = self.root()?;
        let actions: Vec<_> = root
            .page
            .controls
            .iter()
            .filter(|c| button(c))
            .cloned()
            .collect();
        if !root.visible || actions.is_empty() {
            return Err(Invalid);
        }
        let page = self.child.as_ref().filter(|w| w.visible).map(|w| {
            let mut page = w.page.clone();
            page.controls.retain(|c| c.visible);
            page
        });
        let title = root.page.title.clone();
        let text = root
            .page
            .controls
            .iter()
            .find(|c| c.kind == Kind::Label && c.visible && !c.text.is_empty())
            .map(|c| c.text.clone())
            .unwrap_or_default();
        self.turn += 1;
        self.waiting = true;
        Ok(Reply::Wait(Message {
            title,
            text,
            icon: DialogIcon::None,
            primary: None,
            can_cancel: actions.iter().any(|c| c.id == 2),
            form: Some(Form {
                turn: self.turn,
                actions,
                page,
            }),
        }))
    }

    pub(crate) fn call(
        &mut self,
        call: Call,
        mem: &mut Memory,
        args: [u64; 4],
        sp: u64,
    ) -> Result<Reply> {
        use Call::*;
        let [a, b, c, d] = args;
        if self.waiting || (self.result.is_some() && call != PostQuitMessage) {
            return Err(Invalid);
        }
        let result = match call {
            InitCommonControls => 0,
            // One built-in text class. There is no DLL lookup, filesystem
            // access, symbol resolver or mapping of library code.
            LoadLibraryW if wide(mem, a, 32, 1, "")?.eq_ignore_ascii_case("riched32.dll") => 0x5000,
            CreateBrushIndirect => {
                if mem.number(a, 4)? != 0
                    || mem.number(a.checked_add(4).ok_or(Invalid)?, 4)? > 0x00ff_ffff
                    || mem.number(a.checked_add(8).ok_or(Invalid)?, 8)? != 0
                {
                    return Err(Invalid);
                }
                0x5001 // single local BS_SOLID brush
            }
            DialogBoxParamW | CreateDialogParamW => {
                return self.open(call == CreateDialogParamW, args, mem.stack_arg(sp, 4)?);
            }
            GetDlgItem if a == self.root()?.handle && b as i32 > 0 => {
                self.root()?.handle_for(b as u32).unwrap_or(0)
            }
            SetWindowTextW => {
                let root = self.root.as_mut().ok_or(Invalid)?;
                if a == root.handle {
                    root.page.title = wide(mem, b, 64, 1, "")?;
                } else {
                    let index = root.item(a)?;
                    let control = &mut root.page.controls[index];
                    let limit = match control.kind {
                        Kind::Button => 24,
                        Kind::Label => 64,
                        _ => return Err(Invalid),
                    };
                    control.text = wide(mem, b, limit, 1, "")?;
                }
                1
            }
            ShowWindow if matches!(b as u32, 0 | 1 | 5 | 8) => {
                let root = self.root.as_mut().ok_or(Invalid)?;
                let visible = if a == root.handle {
                    &mut root.visible
                } else if let Some(child) = self.child.as_mut().filter(|w| w.handle == a) {
                    &mut child.visible
                } else {
                    let slot = root.item(a)?;
                    &mut root.page.controls[slot].visible
                };
                u64::from(core::mem::replace(visible, b as u32 != 0))
            }
            SendMessageW
                if a == self.root()?.handle
                    && b == WM_COMMAND
                    && d == 0
                    && (1..=3).contains(&c) =>
            {
                let root = self.root()?;
                let index = root.item(root.handle_for(c as u32).ok_or(Invalid)?)?;
                if !button(&root.page.controls[index]) {
                    return Err(Invalid);
                }
                return Ok(Reply::Invoke(Invoke {
                    address: self.procedure,
                    args,
                    end: Completion::Send,
                }));
            }
            GetWindowRect => {
                let root = self.root()?;
                let r = &root.page.controls[root.item(a)?];
                let mut rect = [0; 16];
                for (out, n) in rect.as_chunks_mut::<4>().0.iter_mut().zip([
                    r.x,
                    r.y,
                    r.x + r.width,
                    r.y + r.height,
                ]) {
                    out.copy_from_slice(&u32::from(n).to_le_bytes());
                }
                mem.write(b, &rect)?;
                1
            }
            // The private parent origin is always (0, 0) in logical units.
            ScreenToClient if a == self.root()?.handle => {
                let p = mem.number(b, 8)?;
                mem.store(b, 8, p)?;
                1
            }
            SetWindowPos if b == 0 && mem.stack_arg(sp, 6)? as u32 == 0x15 => {
                let child = self
                    .child
                    .as_ref()
                    .filter(|w| w.handle == a)
                    .ok_or(Invalid)?;
                let parent = &self.root()?.page;
                if c as u32 > u32::from(parent.width.saturating_sub(child.page.width))
                    || d as u32 > u32::from(parent.height.saturating_sub(child.page.height))
                {
                    return Err(Invalid);
                }
                1
            }
            DestroyWindow if self.child.as_ref().is_some_and(|w| w.handle == a) => {
                self.child = None;
                1
            }
            EndDialog if a == self.root()?.handle => {
                self.result = Some(b);
                1
            }
            PostQuitMessage if self.result.is_some() && a as u32 == 0 => 0,
            _ => return Err(Invalid),
        };
        Ok(Reply::Value(result))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{image::Plan, memory::STACK_TOP};

    fn control(id: u32) -> Control {
        Control {
            id,
            kind: Kind::Button,
            x: 5,
            y: 6,
            width: 50,
            height: 12,
            text: "OK".into(),
            visible: true,
            enabled: true,
        }
    }
    fn sample() -> State {
        let root = Page {
            id: 11,
            width: 120,
            height: 80,
            controls: alloc::vec![control(1), control(2)],
            title: "Test".into(),
            child: false,
        };
        let page = Page {
            id: 12,
            width: 98,
            height: 48,
            controls: alloc::vec![control(4)],
            title: "".into(),
            child: true,
        };
        State::new(0x140000000, alloc::vec![root, page])
    }

    #[test]
    fn native_modal_continuation_accepts_only_the_next_visible_turn() {
        use crate::{DialogAnswer::Command, Task};
        let task = Task::new(
            "window.exe",
            include_bytes!("../../tests/examples/window.exe").to_vec(),
            &[],
        )
        .unwrap()
        .with_window()
        .unwrap();
        let prompt = |turn| Message {
            title: "Test".into(),
            text: "".into(),
            icon: DialogIcon::Question,
            primary: None,
            can_cancel: false,
            form: Some(Form {
                turn,
                actions: alloc::vec![control(1)],
                page: None,
            }),
        };
        let pause = |turn| task.park_dialog(prompt(turn), alloc::boxed::Box::new(turn));
        assert!(task.begin_dialog::<u16>().unwrap().is_none());
        assert!(pause(2).is_err());
        for turn in 1..=3 {
            pause(turn).unwrap();
            assert!(pause(turn).is_err());
            let button = crate::DialogAnswer::Button { turn, cancel: false };
            assert!(task.answer(button).is_err());
            assert!(task.answer(Command { turn: turn - 1, id: 1 }).is_err());
            assert!(task.answer(Command { turn, id: 2 }).is_err());
            let answer = Command { turn, id: 1 };
            task.answer(answer).unwrap();
            assert!(task.answer(answer).is_err());
            let (choice, saved) = task.begin_dialog::<u16>().unwrap().unwrap();
            assert_eq!((choice, *saved), (answer, turn));
            assert!(pause(turn).is_err());
            assert!(pause(turn + 2).is_err());
        }
    }

    #[test]
    fn dialog_turns_bind_to_visible_commands_and_a_single_private_owner() {
        let mut state = sample();
        let root = [state.image, 11, 0, 123];
        assert!(state.open(false, [0, 11, 0, 123], 0).is_err());
        assert!(state.open(false, root, 1).is_err());
        let Reply::Invoke(call) = state.open(false, root, 0).unwrap() else {
            panic!()
        };
        assert_eq!(call.args, [ROOT, WM_INITDIALOG, 0, 0]);
        assert!(state.open(false, root, 0).is_err());
        assert!(state.open(true, [state.image, 12, 5, 456], 0).is_err());
        let Reply::Invoke(child) = state.open(true, [state.image, 12, ROOT, 456], 0).unwrap()
        else {
            panic!()
        };
        assert!(state.open(true, [state.image, 12, ROOT, 456], 0).is_err());
        let Reply::Value(handle) = state.complete(child.end, 0).unwrap() else {
            panic!()
        };
        let mut mem =
            Memory::new(&Plan::read(include_bytes!("../../tests/examples/hello.exe")).unwrap())
                .unwrap();
        let sp = STACK_TOP - 128;
        assert!(
            state
                .call(Call::ShowWindow, &mut mem, [handle, 5, 0, 0], sp)
                .is_ok()
        );
        state.root.as_mut().unwrap().page.controls[1].enabled = false;
        let Reply::Wait(message) = state.complete(call.end, 0).unwrap() else {
            panic!()
        };
        let form = message.form.unwrap();
        assert_eq!(form.page.as_ref().unwrap().id, 12);
        assert_eq!(form.label(1), Some("OK"));
        assert_eq!(form.label(2), None);
        assert!(state.command(0, 1).is_err());
        assert!(state.command(1, 2).is_err());
        assert!(state.command(1, 4).is_err());
        let next = state.command(1, 1).unwrap();
        assert_eq!(next.args, [ROOT, WM_COMMAND, 1, ROOT + 1]);
        assert!(state.command(1, 1).is_err());
        state
            .call(Call::DestroyWindow, &mut mem, [handle, 0, 0, 0], sp)
            .unwrap();
        assert!(
            state
                .call(Call::ShowWindow, &mut mem, [handle, 5, 0, 0], sp)
                .is_err()
        );
        state.complete(next.end, 0).unwrap();
        assert!(state.command(1, 1).is_err());
        state.command(2, 1).unwrap();
        state.turn = MAX_TURNS;
        assert!(matches!(
            state.complete(Completion::Modal, 0),
            Err(Error::Limit)
        ));
    }

    #[test]
    fn no_external_modules_windows_or_messages() {
        let mut state = sample();
        state.open(false, [state.image, 11, 0, 123], 0).unwrap();
        let mut mem =
            Memory::new(&Plan::read(include_bytes!("../../tests/examples/hello.exe")).unwrap())
                .unwrap();
        let sp = STACK_TOP - 128;
        mem.write(sp, &[b'X', 0, 0, 0]).unwrap();
        for (api, args) in [
            (Call::LoadLibraryW, [sp, 0, 0, 0]),
            (Call::SendMessageW, [0, WM_COMMAND, 1, 0]),
            (Call::SendMessageW, [ROOT, 0x10, 1, 0]),
            (Call::GetDlgItem, [ROOT + 1, 1, 0, 0]),
            (Call::EndDialog, [ROOT + 1, 0, 0, 0]),
            (Call::SetWindowTextW, [ROOT, STACK_TOP, 0, 0]),
            (Call::ScreenToClient, [ROOT, STACK_TOP - 4, 0, 0]),
        ] {
            assert!(state.call(api, &mut mem, args, sp).is_err());
        }
        state
            .call(Call::EndDialog, &mut mem, [ROOT, 9, 0, 0], sp)
            .unwrap();
        assert!(matches!(
            state.complete(Completion::Modal, 0),
            Ok(Reply::Value(9))
        ));
        assert!(
            state
                .call(Call::ShowWindow, &mut mem, [ROOT, 5, 0, 0], sp)
                .is_err()
        );
    }
}
