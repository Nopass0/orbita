//! One pending USER32 interaction per reviewed binary. A new question
//! needs a fresh answer. No worker waits while the user reads the text.
use super::{Error, Result, Task, memory::Memory, plain};
#[cfg(not(any(target_os = "uefi", target_os = "none")))]
use super::cpu::Frame;
use alloc::{boxed::Box, string::String, sync::Arc, vec::Vec};
use orbita_sync::Mutex;

/// A plain-text question from an isolated Windows program. The trusted
/// window frame and all button labels come from Orbita, never this text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    /// Caption up to 64 UTF-16 units without newlines.
    pub title: String,
    /// Body up to 256 UTF-16 units, at most four explicit lines.
    pub text: String,
    /// Standard Win32 icon family. No external icon data is accepted.
    pub icon: DialogIcon,
    /// Primary action of a plain message box. A resource-backed form
    /// defines its own actions and leaves this field empty.
    pub primary: Option<DialogPrimary>,
    /// Whether the caller requested an additional Cancel button.
    pub can_cancel: bool,
    /// An active resource-backed dialog, distinct from a message box.
    pub form: Option<crate::wizard::Form>,
}

/// The first action in a standard Win32 message box. The application
/// can choose a supported pair, never its labels or Win32 result codes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogPrimary {
    /// MB_OK or MB_OKCANCEL.
    Ok,
    /// MB_YESNO. No is a choice, never an implicit cancellation.
    Yes,
    /// MB_RETRYCANCEL.
    Retry,
}

/// The standard message category requested by the application.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogIcon {
    /// No category was specified.
    None,
    /// MB_ICONERROR.
    Error,
    /// MB_ICONQUESTION.
    Question,
    /// MB_ICONWARNING.
    Warning,
    /// MB_ICONINFORMATION.
    Information,
}

/// A choice made in the local Packages review window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogAnswer {
    /// IDOK for a single, unnumbered message.
    Ok,
    /// IDCANCEL for a single, unnumbered MB_OKCANCEL message.
    Cancel,
    /// A button on the specific MessageBox shown to the user.
    /// Numbered responses allow the application to request another box.
    Button {
        /// Ordinal returned by [Task::message_with_turn].
        turn: u16,
        /// False for IDOK, true for IDCANCEL on MB_OKCANCEL.
        cancel: bool,
    },
    /// IDYES or IDNO for this specific MB_YESNO message.
    YesNo {
        /// Ordinal returned by [Task::message_with_turn].
        turn: u16,
        /// True for IDYES and false for IDNO.
        yes: bool,
    },
    /// IDRETRY or IDCANCEL for this specific MB_RETRYCANCEL message.
    RetryCancel {
        /// Ordinal returned by [Task::message_with_turn].
        turn: u16,
        /// True for IDRETRY and false for IDCANCEL.
        retry: bool,
    },
    /// WM_COMMAND for an offered root dialog button in this exact turn.
    Command {
        /// Current snapshot sequence.
        turn: u16,
        /// Visible, enabled button identifier.
        id: u16,
    },
}

impl DialogAnswer {
    /// Win32 result for a message after [Task::begin_dialog] consumed its
    /// exact response. A resource command needs its own dialog callback.
    pub fn message_result(self) -> Option<u64> {
        match self {
            Self::Ok => Some(1),
            Self::Cancel | Self::RetryCancel { retry: false, .. } => Some(2),
            Self::RetryCancel { retry: true, .. } => Some(4),
            Self::YesNo { yes: true, .. } => Some(6),
            Self::YesNo { yes: false, .. } => Some(7),
            Self::Button { .. } | Self::Command { .. } => None,
        }
    }
}

impl Message {
    /// Get the exact action associated with this offered message button.
    /// `primary` selects OK, Yes or Retry. The secondary action may be
    /// Cancel, No, or absent. Forms use [DialogAnswer::Command] instead.
    pub fn button(&self, turn: u16, primary: bool) -> Option<DialogAnswer> {
        if turn == 0 || self.form.is_some() {
            return None;
        }
        match self.primary? {
            DialogPrimary::Ok if primary || self.can_cancel => Some(DialogAnswer::Button {
                turn,
                cancel: !primary,
            }),
            DialogPrimary::Yes if !self.can_cancel => {
                Some(DialogAnswer::YesNo { turn, yes: primary })
            }
            DialogPrimary::Retry if self.can_cancel => Some(DialogAnswer::RetryCancel {
                turn,
                retry: primary,
            }),
            _ => None,
        }
    }

    pub(super) fn read(
        mem: &Memory,
        [owner, body, title, style]: [u64; 4],
        utf16: bool,
    ) -> Result<Self> {
        // No owners, user-specified icons, default buttons, modality or
        // desktop flags. Win64 passes the flags as a 32-bit UINT.
        let flags = style as u32;
        if owner != 0 || flags & !0x7f != 0 {
            return Err(Error::Service);
        }
        let (primary, can_cancel) = match flags & 0x0f {
            0 => (DialogPrimary::Ok, false),
            1 => (DialogPrimary::Ok, true),
            4 => (DialogPrimary::Yes, false),
            5 => (DialogPrimary::Retry, true),
            _ => return Err(Error::Service),
        };
        let icon = match flags & 0x70 {
            0x00 => DialogIcon::None,
            0x10 => DialogIcon::Error,
            0x20 => DialogIcon::Question,
            0x30 => DialogIcon::Warning,
            0x40 => DialogIcon::Information,
            _ => return Err(Error::Service),
        };
        let read_text = if utf16 { wide } else { narrow };
        Ok(Self {
            icon,
            title: read_text(mem, title, 64, 1, "Windows")?,
            text: read_text(mem, body, 256, 4, "")?,
            primary: Some(primary),
            can_cancel,
            form: None,
        })
    }
}

pub(super) fn plain_line(text: &str) -> bool {
    plain(text)
        && !text.chars().any(|c| {
            matches!(
                c,
                '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}' | '\u{2029}' | '\u{feff}'
            )
        })
}

fn checked_text(text: String, lines_max: usize) -> Result<String> {
    let text = if text.contains('\r') {
        text.replace("\r\n", "\n")
    } else {
        text
    };
    if text
        .split('\n')
        .enumerate()
        .any(|(i, line)| i >= lines_max || !plain_line(line))
    {
        return Err(Error::Output);
    }
    Ok(text)
}

fn narrow(
    mem: &Memory,
    base: u64,
    limit: usize,
    lines_max: usize,
    fallback: &str,
) -> Result<String> {
    if base == 0 {
        return Ok(String::from(fallback));
    }
    // CP_UTF8 uses at most three bytes per UTF-16 unit, including surrogate pairs.
    let bytes = mem.text(base, 3 * limit + 1, false)?;
    let text = core::str::from_utf8(bytes).map_err(|_| Error::Output)?;
    if text.encode_utf16().count() > limit {
        return Err(Error::Limit);
    }
    checked_text(String::from(text), lines_max)
}

pub(super) fn wide(
    mem: &Memory,
    base: u64,
    limit: usize,
    lines_max: usize,
    fallback: &str,
) -> Result<String> {
    if base == 0 {
        return Ok(String::from(fallback));
    }
    let mut units = Vec::with_capacity(limit);
    for i in 0..=limit {
        let at = base.checked_add((i as u64) * 2).ok_or(Error::Address)?;
        let unit = mem.number(at, 2)? as u16;
        if unit == 0 {
            let text = String::from_utf16(&units).map_err(|_| Error::Output)?;
            return checked_text(text, lines_max);
        }
        if i == limit {
            return Err(Error::Limit);
        }
        units.push(unit);
    }
    Err(Error::Limit)
}

// A native pause holds only owned kernel data. The erased type never
// crosses the ABI and a mismatched continuation is rejected, not cast.
enum Saved {
    #[cfg(not(any(target_os = "uefi", target_os = "none")))]
    Interpreter(Box<Frame>),
    Native(Box<dyn core::any::Any + Send>),
}

// A continuation cannot change its backend or the kernel's frame type.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Owner {
    #[cfg(not(any(target_os = "uefi", target_os = "none")))]
    Reference,
    Native(core::any::TypeId),
}

impl Saved {
    fn owner(&self) -> Owner {
        match self {
            #[cfg(not(any(target_os = "uefi", target_os = "none")))]
            Self::Interpreter(_) => Owner::Reference,
            Self::Native(frame) => Owner::Native(frame.as_ref().type_id()),
        }
    }
}

enum Phase {
    Fresh,
    Running(Owner),
    Waiting(Message, Saved, u16),
    Ready(DialogAnswer, Saved),
    Resumed(DialogAnswer, Owner),
    Closed,
}

pub(super) struct Bridge(Mutex<Phase>);

impl Bridge {
    fn begin(&self, owner: Owner) -> Result<Option<(DialogAnswer, Saved)>> {
        let mut phase = self.0.lock();
        match *phase {
            Phase::Fresh => {
                *phase = Phase::Running(owner);
                Ok(None)
            }
            Phase::Ready(_, _) => {
                let Phase::Ready(answer, frame) = core::mem::replace(&mut *phase, Phase::Closed)
                else {
                    return Err(Error::Service);
                };
                if frame.owner() != owner {
                    drop(phase);
                    return Err(Error::Service);
                }
                *phase = Phase::Resumed(answer, owner);
                // The guest receives only a Win32 result. Keep the ordinal
                // in the bridge so the next call cannot reuse this choice.
                let button = match answer {
                    DialogAnswer::Button { cancel: false, .. } => DialogAnswer::Ok,
                    DialogAnswer::Button { cancel: true, .. } => DialogAnswer::Cancel,
                    other => other,
                };
                Ok(Some((button, frame)))
            }
            _ => Err(Error::Service),
        }
    }

    #[cfg(not(any(target_os = "uefi", target_os = "none")))]
    pub(super) fn start(&self) -> Result<Option<(DialogAnswer, Box<Frame>)>> {
        match self.begin(Owner::Reference)? {
            Some((answer, Saved::Interpreter(frame))) => Ok(Some((answer, frame))),
            Some(_) => Err(Error::Service),
            None => Ok(None),
        }
    }

    fn park(&self, message: Message, frame: Saved) -> Result<()> {
        let mut phase = self.0.lock();
        // Reject contradictory snapshots before publishing any controls.
        if message.form.is_some() {
            if message.primary.is_some() {
                return Err(Error::Service);
            }
        } else if message.button(1, true).is_none() {
            return Err(Error::Service);
        }
        let previous = match *phase {
            Phase::Running(owner) if owner == frame.owner() => None,
            Phase::Resumed(answer, owner) if owner == frame.owner() => Some(answer),
            _ => return Err(Error::Service),
        };
        // Neither flow can enter the other. A legacy one-shot response
        // cannot open another box or advance a resource-backed dialog.
        let turn = match (previous, &message.form) {
            (None, None) => 1,
            (None, Some(form)) if form.turn == 1 => 1,
            (
                Some(
                    DialogAnswer::Button { turn, .. }
                    | DialogAnswer::YesNo { turn, .. }
                    | DialogAnswer::RetryCancel { turn, .. },
                ),
                None,
            ) => turn
                .checked_add(1)
                .filter(|n| *n <= crate::wizard::MAX_TURNS)
                .ok_or(Error::Limit)?,
            (Some(DialogAnswer::Command { turn, .. }), Some(form))
                if turn.checked_add(1) == Some(form.turn) =>
            {
                form.turn
            }
            _ => return Err(Error::Service),
        };
        *phase = Phase::Waiting(message, frame, turn);
        Ok(())
    }

    #[cfg(not(any(target_os = "uefi", target_os = "none")))]
    pub(super) fn suspend(&self, message: Message, frame: Frame) -> Result<()> {
        self.park(message, Saved::Interpreter(Box::new(frame)))
    }
}

impl Task {
    /// Bind a reviewed Windows invocation to its local native dialog.
    /// Only the window owner may initiate this invocation. CLI tasks
    /// without a binding never request desktop interaction.
    pub fn with_window(self) -> Result<Self> {
        self.bind_window(None)
    }

    /// Supply one explicitly approved immutable version to this invocation.
    /// Insert the literal basename before the reviewed argument list. The
    /// application receives no directory, writable handle or inherited stdin.
    pub fn with_window_document(self, name: &str, data: Arc<Vec<u8>>) -> Result<Self> {
        self.bind_window(Some((name, data)))
    }

    fn bind_window(mut self, document: Option<(&str, Arc<Vec<u8>>)>) -> Result<Self> {
        self.signal.check()?;
        if self.window.is_some() || self.stdin.is_some() || self.selected.is_some() {
            return Err(Error::Service);
        }
        // This check selects the interaction type only. The native loader
        // still validates every segment, import and permission at launch.
        let imports = match self.signal.reviewed_dialog {
            Some(imports) => imports,
            None => super::DialogImports::checked(&self.inspect()?).ok_or(Error::Service)?,
        };
        if let Some((name, data)) = document {
            if imports != super::DialogImports::Document || Arc::ptr_eq(&self.source, &data) {
                return Err(Error::Service);
            }
            if !super::input_name(name)
                || !plain_line(name)
                || !super::valid_args(&self.argv[1..], Some(name))
            {
                return Err(Error::Arguments);
            }
            // Usually the UI has just bound fresh arguments. Reuse them
            // without an extra cancellation token or temporary invocation.
            Arc::make_mut(&mut self.argv).insert(1, String::from(name));
            self.selected = Some(Arc::new(super::Selected { name: name.into(), data }));
        }
        self.window = Some(Arc::new(Bridge(Mutex::new(Phase::Fresh))));
        Ok(self)
    }

    /// Begin a native dialog or take a previously answered continuation.
    /// The kernel chooses the opaque type. The UI can only supply the
    /// answer authorized by the current question.
    pub fn begin_dialog<T: Send + 'static>(&self) -> Result<Option<(DialogAnswer, Box<T>)>> {
        self.signal.check()?;
        let bridge = self.window.as_ref().ok_or(Error::WindowRequired)?;
        match bridge.begin(Owner::Native(core::any::TypeId::of::<T>()))? {
            None => Ok(None),
            Some((answer, Saved::Native(frame))) => Ok(Some((
                answer,
                frame.downcast().map_err(|_| Error::Service)?,
            ))),
            #[cfg(not(any(target_os = "uefi", target_os = "none")))]
            Some((_, Saved::Interpreter(_))) => Err(Error::Service),
        }
    }

    /// Retain the suspended state until one explicit local choice. The
    /// last task owner frees all data even if no button is ever pressed.
    pub fn park_dialog<T: Send + 'static>(&self, message: Message, frame: Box<T>) -> Result<()> {
        self.signal.check()?;
        self.window
            .as_ref()
            .ok_or(Error::WindowRequired)?
            .park(message, Saved::Native(frame))
    }

    /// Read the question after a worker reports [Error::AwaitingUser].
    pub fn message(&self) -> Result<Message> {
        self.message_with_turn().map(|(message, _)| message)
    }

    /// Read the message and its one-based ordinal under the same lock.
    /// Use [Message::button] with this ordinal for sequential messages.
    /// Resource-backed forms continue to use [DialogAnswer::Command].
    pub fn message_with_turn(&self) -> Result<(Message, u16)> {
        self.signal.check()?;
        let bridge = self.window.as_ref().ok_or(Error::Service)?;
        let phase = bridge.0.lock();
        let Phase::Waiting(message, _, turn) = &*phase else {
            return Err(Error::Service);
        };
        Ok((message.clone(), *turn))
    }

    /// Bind one explicit local button choice. A second worker can then
    /// resume the same private memory, registers and instruction budget.
    pub fn answer(&self, choice: DialogAnswer) -> Result<()> {
        self.signal.check()?;
        let bridge = self.window.as_ref().ok_or(Error::Service)?;
        let mut phase = bridge.0.lock();
        let Phase::Waiting(message, _, offered) = &*phase else {
            return Err(Error::Service);
        };
        match (&message.form, choice) {
            (None, DialogAnswer::Ok)
                if *offered == 1 && message.primary == Some(DialogPrimary::Ok) => {}
            (None, DialogAnswer::Cancel)
                if *offered == 1
                    && message.primary == Some(DialogPrimary::Ok)
                    && message.can_cancel => {}
            (None, answer)
                if [true, false]
                    .into_iter()
                    .any(|primary| message.button(*offered, primary) == Some(answer)) => {}
            (Some(form), DialogAnswer::Command { turn, id })
                if turn == form.turn && form.label(id).is_some() => {}
            _ => return Err(Error::Arguments),
        }
        let Phase::Waiting(_, frame, _) = core::mem::replace(&mut *phase, Phase::Closed) else {
            return Err(Error::Service);
        };
        *phase = Phase::Ready(choice, frame);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{cpu, image::Plan, memory::STACK_TOP, platform::Api};

    const EXE: &[u8] = include_bytes!("../tests/examples/window.exe");

    fn reviewed() -> Task {
        Task::new("window.exe", EXE.to_vec(), &[]).unwrap()
    }

    #[test]
    fn public_review_metadata_cannot_grant_a_window_or_a_document() {
        let mut review = crate::Review::inspect(reviewed()).unwrap();
        review.info.imports.extend(["ReadFile", "CreateFileW"]);
        assert!(review.info.accepts_window_document());
        let task = review.task.with_arguments(&[]).unwrap();
        assert!(task.signal.reviewed_dialog == Some(crate::DialogImports::Prompt));
        assert!(matches!(
            task.with_window_document("input.txt", Arc::new(Vec::new())),
            Err(Error::Service)
        ));
        review.task = Task::new("forged.exe", b"MZ".to_vec(), &[]).unwrap();
        assert!(review.task.with_window().is_err());
    }

    #[test]
    fn document_is_a_single_read_only_version_bound_to_one_reviewed_window() {
        // Parser fixture only. Replace two unused imports with shorter
        // ones to describe a dialog that consumes a file, without running it.
        let mut raw = EXE.to_vec();
        for (before, after) in [("GetStdHandle", "CreateFileW"), ("WriteFile", "ReadFile")] {
            let at = raw.windows(before.len()).position(|s| s == before.as_bytes()).unwrap();
            raw[at..at + before.len()].fill(0);
            raw[at..at + after.len()].copy_from_slice(after.as_bytes());
        }
        let task = Task::new("ask.exe", raw, &["--preview".into()]).unwrap();
        assert!(task.inspect().unwrap().accepts_window_document());
        let data = Arc::new(alloc::vec![0x7e; 1024 * 1024 + 1]);
        let doc = |task: Task| task.with_window_document("two words.txt", data.clone());
        assert!(doc(reviewed()).is_err());
        assert!(doc(task.clone().with_stdin(Vec::new()).unwrap()).is_err());
        assert!(doc(task.clone().with_input("old.txt", Vec::new()).unwrap()).is_err());
        assert!(doc(task.clone().with_window().unwrap()).is_err());
        assert!(task.clone().with_window_document("same.txt", task.source.clone()).is_err());
        for name in ["file/other", "../doc", "COM1.txt", "x:y", "a\u{200d}b"] {
            assert!(task.clone().with_window_document(name, data.clone()).is_err());
        }
        let shared = crate::Review::inspect(task.clone()).unwrap().task;
        assert!(shared.signal.reviewed_dialog.is_none());
        assert!(doc(shared).is_ok());
        let fresh = task.with_arguments(&["--preview".into()]).unwrap();
        let approved = crate::Review::inspect(fresh).unwrap().task;
        assert!(approved.signal.reviewed_dialog == Some(crate::DialogImports::Document));
        let full = approved.with_arguments(&alloc::vec![String::new(); 32]).unwrap();
        assert!(matches!(doc(full), Err(Error::Arguments)));
        let full = approved.with_arguments(&alloc::vec!["x".repeat(512); 8]).unwrap();
        assert!(matches!(doc(full), Err(Error::Arguments)));
        let bound = doc(approved).unwrap();
        assert_eq!(task.arguments(), ["ask.exe", "--preview"]);
        assert_eq!(bound.arguments(), ["ask.exe", "two words.txt", "--preview"]);
        assert!(Arc::ptr_eq(&bound.selected.as_ref().unwrap().data, &data));
        assert!(bound.native_program().is_none());
        assert!(bound.native_window().unwrap().is_ok());
        assert!(bound.with_arguments(&[]).is_err());
        assert!(doc(bound).is_err());
        task.cancellation().cancel();
        assert!(matches!(doc(task), Err(Error::Cancelled)));
    }

    #[test]
    fn plain_boxes_accept_both_encodings_and_only_the_four_supported_button_sets() {
        let mem = Memory::new(&Plan::read(EXE).unwrap()).unwrap();
        for wide in [false, true] {
            for (flags, expected, cancel) in [
                (0, DialogPrimary::Ok, false),
                (1, DialogPrimary::Ok, true),
                (4, DialogPrimary::Yes, false),
                (5, DialogPrimary::Retry, true),
            ] {
                let prompt = Message::read(&mem, [0, 0, 0, flags | 0x20], wide).unwrap();
                assert_eq!(prompt.icon, DialogIcon::Question);
                assert_eq!(prompt.primary, Some(expected));
                assert_eq!(prompt.can_cancel, cancel);
                assert!(prompt.button(0, true).is_none());
                assert!(prompt.button(1, true).is_some());
                assert_eq!(prompt.button(1, false).is_some(), flags != 0);
            }
            for flags in [2, 3, 6, 7, 8, 9, 15, 0x54, 0x85, 0x104, 0x1005, 0x40004] {
                assert_eq!(
                    Message::read(&mem, [0, 0, 0, flags], wide),
                    Err(Error::Service)
                );
            }
        }
    }

    #[test]
    fn numbered_yes_no_and_retry_cancel_continue_only_their_own_question() {
        let mem = Memory::new(&Plan::read(EXE).unwrap()).unwrap();
        for positive in [false, true] {
            let task = reviewed().with_window().unwrap();
            assert!(task.begin_dialog::<u64>().unwrap().is_none());
            for (turn, flags, reply, wrong, code) in [
                (
                    1,
                    4,
                    DialogAnswer::YesNo {
                        turn: 1,
                        yes: positive,
                    },
                    DialogAnswer::RetryCancel {
                        turn: 1,
                        retry: positive,
                    },
                    if positive { 6 } else { 7 },
                ),
                (
                    2,
                    5,
                    DialogAnswer::RetryCancel {
                        turn: 2,
                        retry: positive,
                    },
                    DialogAnswer::YesNo {
                        turn: 2,
                        yes: positive,
                    },
                    if positive { 4 } else { 2 },
                ),
                (
                    3,
                    4,
                    DialogAnswer::YesNo {
                        turn: 3,
                        yes: positive,
                    },
                    DialogAnswer::YesNo {
                        turn: 1,
                        yes: positive,
                    },
                    if positive { 6 } else { 7 },
                ),
            ] {
                let prompt = Message::read(&mem, [0, 0, 0, flags], turn != 2).unwrap();
                let frame = Box::new(0x1_0000_0000u64 + u64::from(turn));
                task.park_dialog(prompt.clone(), frame.clone()).unwrap();
                let offered = task.message_with_turn().unwrap();
                assert_eq!(offered, (prompt.clone(), turn));
                assert_eq!(prompt.button(turn, positive), Some(reply));
                for other in [
                    DialogAnswer::Ok,
                    DialogAnswer::Cancel,
                    DialogAnswer::Button { turn, cancel: true },
                    DialogAnswer::Button {
                        turn,
                        cancel: false,
                    },
                    DialogAnswer::Command {
                        turn,
                        id: code as u16,
                    },
                    prompt.button(turn + 1, positive).unwrap(),
                    wrong,
                ] {
                    assert_eq!(task.answer(other), Err(Error::Arguments));
                    assert_eq!(task.message_with_turn().unwrap(), offered);
                }
                task.answer(reply).unwrap();
                assert_eq!(task.answer(reply), Err(Error::Service));
                let (answer, state) = task.begin_dialog::<u64>().unwrap().unwrap();
                assert_eq!(answer.message_result(), Some(code));
                assert_eq!(state, frame);
            }
        }
        assert_eq!(DialogAnswer::Ok.message_result(), Some(1));
        assert_eq!(DialogAnswer::Cancel.message_result(), Some(2));
        assert_eq!(
            DialogAnswer::Command { turn: 1, id: 6 }.message_result(),
            None
        );
    }

    #[test]
    fn malformed_pairs_never_park_and_closing_a_yes_no_box_does_not_mean_no() {
        let mem = Memory::new(&Plan::read(EXE).unwrap()).unwrap();
        let task = reviewed().with_window().unwrap();
        assert!(task.begin_dialog::<u64>().unwrap().is_none());
        for (primary, can_cancel) in [
            (None, false),
            (Some(DialogPrimary::Yes), true),
            (Some(DialogPrimary::Retry), false),
        ] {
            let mut bad = Message::read(&mem, [0, 0, 0, 4], false).unwrap();
            bad.primary = primary;
            bad.can_cancel = can_cancel;
            assert_eq!(task.park_dialog(bad, Box::new(1u64)), Err(Error::Service));
        }
        let good = Message::read(&mem, [0, 0, 0, 4], true).unwrap();
        task.park_dialog(good, Box::new(1u64)).unwrap();
        task.cancellation().cancel();
        let no = DialogAnswer::YesNo {
            turn: 1,
            yes: false,
        };
        assert_eq!(task.answer(no), Err(Error::Cancelled));
        assert_eq!(task.begin_dialog::<u64>(), Err(Error::Cancelled));
    }

    #[test]
    fn native_message_owns_a_single_typed_continuation_and_rejects_replay() {
        let prompt = Message {
            title: "Test".into(),
            text: "Continue?".into(),
            icon: DialogIcon::Question,
            primary: Some(DialogPrimary::Ok),
            can_cancel: true,
            form: None,
        };
        let task = reviewed();
        assert!(task.native_window().is_none());
        assert_eq!(task.begin_dialog::<u64>(), Err(Error::WindowRequired));
        let bound = task.with_window().unwrap();
        let image = bound.native_window().unwrap().unwrap();
        assert!(image.imports().contains(&crate::native::WinCall::Message));
        assert!(bound.native_image().is_none());
        assert!(bound.begin_dialog::<u64>().unwrap().is_none());
        assert_eq!(bound.begin_dialog::<u64>(), Err(Error::Service));
        bound.park_dialog(prompt.clone(), Box::new(73_u64)).unwrap();
        assert_eq!(bound.message(), Ok(prompt.clone()));
        assert_eq!(
            bound.answer(DialogAnswer::Command { turn: 0, id: 1 }),
            Err(Error::Arguments)
        );
        bound.answer(DialogAnswer::Cancel).unwrap();
        assert_eq!(bound.answer(DialogAnswer::Ok), Err(Error::Service));
        assert_eq!(
            bound.clone().begin_dialog::<u64>(),
            Ok(Some((DialogAnswer::Cancel, Box::new(73))))
        );
        assert_eq!(
            bound.park_dialog(prompt, Box::new(1_u64)),
            Err(Error::Service)
        );
        assert_eq!(bound.begin_dialog::<u64>(), Err(Error::Service));
    }

    #[test]
    fn numbered_boxes_accept_only_the_visible_choice_and_preserve_the_frame() {
        let box_task = reviewed().with_window().unwrap();
        let mut prompt = Message {
            title: "Photo".into(),
            text: "Continue?".into(),
            icon: DialogIcon::Question,
            primary: Some(DialogPrimary::Ok),
            can_cancel: true,
            form: None,
        };
        let button = |turn, cancel| DialogAnswer::Button { turn, cancel };
        assert!(box_task.begin_dialog::<u64>().unwrap().is_none());
        for turn in 1..=crate::wizard::MAX_TURNS {
            prompt.can_cancel = turn % 2 == 0;
            let token = 100 + u64::from(turn);
            let pause = || box_task.park_dialog(prompt.clone(), Box::new(token));
            assert_eq!(
                box_task.park_dialog(prompt.clone(), Box::new(0u32)),
                Err(Error::Service)
            );
            pause().unwrap();
            assert_eq!(pause(), Err(Error::Service));
            let offered = (prompt.clone(), turn);
            assert_eq!(box_task.message_with_turn().unwrap(), offered);
            for stale in [
                button(turn - 1, false),
                button(turn + 1, false),
                DialogAnswer::Command { turn, id: 1 },
            ] {
                assert_eq!(box_task.answer(stale), Err(Error::Arguments));
            }
            if turn > 1 {
                for stale in [DialogAnswer::Ok, DialogAnswer::Cancel] {
                    assert_eq!(box_task.answer(stale), Err(Error::Arguments));
                }
            }
            if !prompt.can_cancel {
                assert_eq!(box_task.answer(button(turn, true)), Err(Error::Arguments));
            }
            assert_eq!(box_task.message_with_turn().unwrap(), offered);
            let choice = button(turn, prompt.can_cancel);
            let result = if prompt.can_cancel {
                DialogAnswer::Cancel
            } else {
                DialogAnswer::Ok
            };
            box_task.answer(choice).unwrap();
            assert_eq!(box_task.answer(choice), Err(Error::Service));
            assert_eq!(box_task.message_with_turn(), Err(Error::Service));
            assert_eq!(pause(), Err(Error::Service));
            assert_eq!(
                box_task.begin_dialog::<u64>(),
                Ok(Some((result, Box::new(token))))
            );
            assert_eq!(box_task.begin_dialog::<u64>(), Err(Error::Service));
        }
        assert_eq!(
            box_task.park_dialog(prompt, Box::new(1u64)),
            Err(Error::Limit)
        );
    }

    #[test]
    fn cancellation_and_wrong_resume_type_close_numbered_boxes() {
        let prompt = Message {
            title: "Reading".into(),
            text: "Next file".into(),
            icon: DialogIcon::None,
            primary: Some(DialogPrimary::Ok),
            can_cancel: false,
            form: None,
        };
        for mismatch in [false, true] {
            let task = reviewed().with_window().unwrap();
            let park = || task.park_dialog(prompt.clone(), Box::new(7u64));
            task.begin_dialog::<u64>().unwrap();
            park().unwrap();
            task.answer(DialogAnswer::Button {
                turn: 1,
                cancel: false,
            })
            .unwrap();
            if mismatch {
                assert_eq!(task.begin_dialog::<u32>(), Err(Error::Service));
                assert_eq!(task.begin_dialog::<u64>(), Err(Error::Service));
                assert_eq!(park(), Err(Error::Service));
            } else {
                task.begin_dialog::<u64>().unwrap();
                park().unwrap();
                let answer = DialogAnswer::Button {
                    turn: 2,
                    cancel: false,
                };
                task.cancellation().cancel();
                assert_eq!(task.answer(answer), Err(Error::Cancelled));
                assert_eq!(task.message_with_turn(), Err(Error::Cancelled));
                assert_eq!(task.begin_dialog::<u64>(), Err(Error::Cancelled));
            }
        }
    }

    #[test]
    fn native_dialog_rejects_a_mismatched_type_and_cancelled_owner() {
        for cancel in [true, false] {
            let task = reviewed().with_window().unwrap();
            assert!(task.begin_dialog::<u32>().unwrap().is_none());
            let prompt = Message {
                title: "Title".into(),
                text: "Body".into(),
                icon: DialogIcon::Information,
                primary: Some(DialogPrimary::Ok),
                can_cancel: false,
                form: None,
            };
            task.park_dialog(prompt, Box::new(4_u32)).unwrap();
            assert_eq!(task.answer(DialogAnswer::Cancel), Err(Error::Arguments));
            task.answer(DialogAnswer::Ok).unwrap();
            if cancel {
                task.cancellation().cancel();
                assert_eq!(task.begin_dialog::<u32>(), Err(Error::Cancelled));
            } else {
                assert_eq!(task.begin_dialog::<u64>(), Err(Error::Service));
            }
        }
    }

    #[test]
    fn application_waits_then_uses_explicit_button_and_its_own_return_address() {
        for payload in [EXE, &include_bytes!("../tests/examples/window32.exe")[..]] {
            let reviewed = || Task::new("window.exe", payload.to_vec(), &[]).unwrap();
            let info = reviewed().inspect().unwrap();
            assert_eq!(info.interface, "KERNEL32 · USER32");
            assert!(info.imports.contains(&"MessageBoxW"));
            for (choice, status, output) in [
                (DialogAnswer::Ok, 0, "6 x 7 = 42\r\n"),
                (DialogAnswer::Cancel, 2, "Cancelled\r\n"),
            ] {
                let task = reviewed().with_window().unwrap();
                assert_eq!(task.answer(choice), Err(Error::Service));
                assert_eq!(task.clone().run(), Err(Error::AwaitingUser));
                assert_eq!(task.clone().run(), Err(Error::Service));
                let message = task.message().unwrap();
                assert_eq!(message.title, "Орбита · Математика");
                assert_eq!(message.text, "Показать результат 6 × 7?");
                assert!(message.can_cancel);
                task.answer(choice).unwrap();
                assert_eq!(task.answer(choice), Err(Error::Service));
                assert_eq!(task.message(), Err(Error::Service));
                let result = task.clone().run().unwrap();
                assert_eq!(result.stdout, output);
                assert_eq!(result.stderr, "");
                assert_eq!(result.code, status);
                assert_eq!(task.run(), Err(Error::Service));
            }
        }
    }

    #[test]
    fn message_box_a_waits_for_a_reviewed_answer_in_both_pe_formats() {
        assert_eq!(
            Api::parse(b"User32.DLL", b"MessageBoxA"),
            Ok(Api::MessageBoxA)
        );
        assert_eq!(
            Api::parse(b"user32.dll", b"messageboxa"),
            Err(Error::Import)
        );
        for payload in [EXE, &include_bytes!("../tests/examples/window32.exe")[..]] {
            // Reuse the two tiny window.rs examples with their own constant
            // strings encoded as UTF-8. The call and return ABI is unchanged.
            let mut bytes = payload.to_vec();
            let import = bytes
                .windows(12)
                .position(|b| b == b"MessageBoxW\0")
                .unwrap();
            bytes[import + 10] = b'A';
            let title = "Орбита · Математика";
            let text = "Показать результат 6 × 7?";
            for s in [title, text] {
                let words: Vec<_> = s
                    .encode_utf16()
                    .chain([0])
                    .flat_map(u16::to_le_bytes)
                    .collect();
                let pos = bytes.windows(words.len()).position(|b| b == words).unwrap();
                assert!(s.len() < words.len());
                bytes[pos..pos + s.len()].copy_from_slice(s.as_bytes());
                bytes[pos + s.len()] = 0;
            }
            let task = Task::new("window.exe", bytes, &[]).unwrap();
            let info = task.inspect().unwrap();
            assert!(info.requires_window());
            assert!(info.imports.contains(&"MessageBoxA"));
            assert!(!info.imports.contains(&"MessageBoxW"));
            assert_eq!(task.clone().run(), Err(Error::WindowRequired));
            for (choice, status) in [(DialogAnswer::Cancel, 2), (DialogAnswer::Ok, 0)] {
                let task = task.clone().with_window().unwrap();
                let program = if info.bits == 32 {
                    task.native_ia32().unwrap().unwrap()
                } else {
                    task.native_window().unwrap().unwrap()
                };
                assert!(
                    program
                        .imports()
                        .contains(&crate::native::WinCall::MessageA)
                );
                assert_eq!(task.clone().run(), Err(Error::AwaitingUser));
                let question = task.message().unwrap();
                assert_eq!(question.title, title);
                assert_eq!(question.text, text);
                task.answer(choice).unwrap();
                assert_eq!(task.run().unwrap().code, status);
            }
        }
    }

    #[test]
    fn narrow_dialog_enforces_the_same_unit_line_owner_and_style_limits() {
        let mut mem = Memory::new(&Plan::read(EXE).unwrap()).unwrap();
        let at = STACK_TOP - 1024;
        let mut load = |text: &str, title: bool| {
            mem.write(at, text.as_bytes()).unwrap();
            mem.write(at + text.len() as u64, &[0]).unwrap();
            Message::read(
                &mem,
                if title { [0, 0, at, 0] } else { [0, at, 0, 1] },
                false,
            )
        };
        assert_eq!(load(&"界".repeat(64), true).unwrap().title, "界".repeat(64));
        assert_eq!(
            load(&"🙂".repeat(128), false).unwrap().text,
            "🙂".repeat(128)
        );
        assert_eq!(load(&"a".repeat(65), true), Err(Error::Limit));
        assert_eq!(load(&"界".repeat(65), true), Err(Error::Limit));
        assert_eq!(load(&"🙂".repeat(129), false), Err(Error::Limit));
        for bad in [
            "one\n2\n3\n4\n5",
            "a\u{202e}b",
            "a\u{0007}b",
            "a\rb",
            "a\u{200d}",
        ] {
            assert_eq!(load(bad, false), Err(Error::Output));
        }
        assert_eq!(load("title\r\n2", true), Err(Error::Output));
        mem.write(at, b"\xff\0").unwrap();
        assert_eq!(
            Message::read(&mem, [0, at, 0, 0], false),
            Err(Error::Output)
        );
        assert_eq!(
            Message::read(&mem, [0, 0, at, 0], false),
            Err(Error::Output)
        );
        let empty = Message::read(&mem, [0; 4], false).unwrap();
        assert_eq!(empty.title, "Windows");
        assert!(empty.text.is_empty() && !empty.can_cancel);
        for args in [[1, 0, 0, 0], [0, 0, 0, 2], [0, 0, 0, 0x1000]] {
            assert_eq!(Message::read(&mem, args, false), Err(Error::Service));
        }
    }

    #[test]
    fn resume_counts_prior_work_and_observes_cancellation() {
        let task = reviewed().with_window().unwrap();
        assert_eq!(task.clone().run(), Err(Error::AwaitingUser));
        task.answer(DialogAnswer::Ok).unwrap();
        let all_steps = task.run().unwrap().instructions;
        let task = reviewed().with_window().unwrap();
        assert_eq!(task.clone().run(), Err(Error::AwaitingUser));
        task.answer(DialogAnswer::Ok).unwrap();
        assert_eq!(cpu::run(task, all_steps - 1), Err(Error::Budget));
        let task = reviewed().with_window().unwrap();
        assert_eq!(
            cpu::run(task.clone(), all_steps - 1),
            Err(Error::AwaitingUser)
        );
        task.answer(DialogAnswer::Ok).unwrap();
        assert_eq!(task.run(), Err(Error::Budget));
        let task = reviewed().with_window().unwrap();
        assert_eq!(task.clone().run(), Err(Error::AwaitingUser));
        task.cancellation().cancel();
        assert_eq!(task.message(), Err(Error::Cancelled));
        assert_eq!(task.answer(DialogAnswer::Ok), Err(Error::Cancelled));
        assert_eq!(task.run(), Err(Error::Cancelled));
    }

    #[test]
    fn scripts_and_unbound_tasks_cannot_initiate_desktop_interaction() {
        assert_eq!(reviewed().run(), Err(Error::WindowRequired));
        assert_eq!(reviewed().run_inline(), Err(Error::WindowRequired));
        let bound = reviewed().with_window().unwrap();
        assert_eq!(bound.clone().run_inline(), Err(Error::AwaitingUser));
        assert_eq!(
            bound.with_arguments(&[]).unwrap().run(),
            Err(Error::WindowRequired)
        );
        assert!(bound.clone().with_stdin(Vec::new()).is_err());
        assert!(bound.clone().with_input("data.pc", Vec::new()).is_err());
        assert!(bound.with_window().is_err());
        assert!(
            reviewed()
                .with_stdin(Vec::new())
                .unwrap()
                .with_window()
                .is_err()
        );
        let ordinary = include_bytes!("../tests/examples/hello.exe");
        assert!(
            Task::new("app.exe", ordinary.to_vec(), &[])
                .unwrap()
                .with_window()
                .is_err()
        );
        assert_eq!(
            Api::parse(b"kernel32.dll", b"MessageBoxW"),
            Err(Error::Import)
        );
        assert_eq!(
            Api::parse(b"kernel32.dll", b"MessageBoxA"),
            Err(Error::Import)
        );
    }

    #[test]
    fn dialog_text_is_bounded_plain_utf16_from_guest_memory() {
        let mut mem = Memory::new(&Plan::read(EXE).unwrap()).unwrap();
        let at = STACK_TOP - 1024;
        let mut load = |text: &str, title: bool| {
            let bytes: Vec<_> = text
                .encode_utf16()
                .chain([0])
                .flat_map(u16::to_le_bytes)
                .collect();
            mem.write(at, &bytes).unwrap();
            Message::read(
                &mem,
                if title { [0, 0, at, 0] } else { [0, at, 0, 1] },
                true,
            )
        };
        assert_eq!(load("Привет\r\nмир", false).unwrap().text, "Привет\nмир");
        assert_eq!(load("Окно\nитог", true), Err(Error::Output));
        assert_eq!(load("1\n2\n3\n4\n5", false), Err(Error::Output));
        assert_eq!(load("a\u{202e}b", false), Err(Error::Output));
        assert_eq!(load("a\u{0007}b", false), Err(Error::Output));
        assert_eq!(load(&"a".repeat(257), false), Err(Error::Limit));
        assert_eq!(load(&"a".repeat(65), true), Err(Error::Limit));
        assert!(!load(&"a".repeat(64), true).unwrap().can_cancel);
        mem.write(at, &[0, 0xd8, 0, 0]).unwrap();
        assert_eq!(Message::read(&mem, [0, at, 0, 0], true), Err(Error::Output));
        assert_eq!(
            Message::read(&mem, [0, u64::MAX, 0, 0], true),
            Err(Error::Address)
        );
        assert_eq!(
            Message::read(&mem, [0, 0, 0, 0x1000], true),
            Err(Error::Service)
        );
        for (raw, expected) in [
            (0x10, DialogIcon::Error),
            (0x20, DialogIcon::Question),
            (0x30, DialogIcon::Warning),
            (0x40, DialogIcon::Information),
        ] {
            let message = Message::read(&mem, [0, 0, 0, raw | 1], true).unwrap();
            assert!(message.can_cancel);
            assert_eq!(message.icon, expected);
        }
        for flags in [0x50, 0x80, 0x100, 0x10000, 0x40000] {
            assert_eq!(
                Message::read(&mem, [0, 0, 0, flags], true),
                Err(Error::Service)
            );
        }
        assert_eq!(Message::read(&mem, [1, 0, 0, 1], true), Err(Error::Service));
    }

    #[test]
    fn single_button_refuses_cancel_and_resumes_only_with_ok() {
        let mut bytes = EXE.to_vec();
        let offset = bytes
            .windows(6)
            .position(|b| b == [0x41, 0xb9, 1, 0, 0, 0])
            .unwrap();
        bytes[offset + 2] = 0;
        let task = Task::new("notice.exe", bytes, &[])
            .unwrap()
            .with_window()
            .unwrap();
        assert_eq!(task.clone().run(), Err(Error::AwaitingUser));
        assert!(!task.message().unwrap().can_cancel);
        assert_eq!(
            task.answer(DialogAnswer::Command { turn: 1, id: 1 }),
            Err(Error::Arguments)
        );
        assert_eq!(task.answer(DialogAnswer::Cancel), Err(Error::Arguments));
        task.answer(DialogAnswer::Ok).unwrap();
        assert_eq!(task.run().unwrap().code, 0);
    }
}
