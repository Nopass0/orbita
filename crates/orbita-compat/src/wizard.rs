//! Bounded Win32 dialog resources and commands. Templates describe data
//! inside a single private image. No window belongs to another application.
mod resource;
pub(crate) mod state;
use super::{Error, Result};
use alloc::{string::String, vec::Vec};
pub(crate) use resource::read as templates;

pub(crate) const MAX_TURNS: u16 = 24;
const ROOT: u64 = 0x2000;
const CHILD: u64 = 0x3000;
const WM_INITDIALOG: u64 = 0x110;
const WM_COMMAND: u64 = 0x111;

/// One visible dialog control, in the resource's logical dialog units.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Control {
    /// Dialog-local numeric identifier, or u32::MAX for a static label.
    pub id: u32,
    /// Native control type. Only a closed set is represented.
    pub kind: Kind,
    /// Origin in the parent dialog.
    pub x: u16,
    /// Top in the parent dialog.
    pub y: u16,
    /// Logical width.
    pub width: u16,
    /// Logical height.
    pub height: u16,
    /// Bounded plain text, never interpreted as markup or a path.
    pub text: String,
    visible: bool,
    enabled: bool,
}

/// Non-interactive child controls drawn inside a resource dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Plain label.
    Label,
    /// Push button.
    Button,
    /// Radio or check box.
    Toggle,
    /// Group boundary.
    Group,
    /// Text entry.
    Edit,
    /// Multi-line text area.
    RichEdit,
    /// Unresolved icon reference, without external file access.
    Icon,
    /// Horizontal separator.
    Line,
    /// Layout placeholder.
    Frame,
    /// Selection list, tree or combo.
    List,
    /// Progress bar.
    Progress,
}

/// A single snapshot of controls in the active child dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    /// Resource identifier.
    pub id: u16,
    /// Width in dialog units.
    pub width: u16,
    /// Height in dialog units.
    pub height: u16,
    /// Visible controls, clipped to this page.
    pub controls: Vec<Control>,
    title: String,
    child: bool,
}

/// A local modal dialog. Commands are restricted to visible, enabled
/// root buttons with identifiers 1, 2 and 3. No external handles escape.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Form {
    /// Sequence within a single invocation, for rejection of stale input.
    pub turn: u16,
    /// Only these actions are accepted from the local review window.
    pub actions: Vec<Control>,
    /// Current child resource, if the application made one visible.
    pub page: Option<Page>,
}

impl Form {
    /// Return a caption only if this command was offered by the application.
    pub fn label(&self, id: u16) -> Option<&str> {
        self.actions
            .iter()
            .find(|c| c.id == u32::from(id))
            .map(|c| c.text.as_str())
    }
}

// Only the reviewed module/API pairs are callable, never DLL exports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Call {
    LoadLibraryW,
    CreateDialogParamW,
    DestroyWindow,
    DialogBoxParamW,
    EndDialog,
    GetDlgItem,
    GetWindowRect,
    PostQuitMessage,
    ScreenToClient,
    SendMessageW,
    SetWindowPos,
    SetWindowTextW,
    ShowWindow,
    CreateBrushIndirect,
    InitCommonControls,
}

impl Call {
    pub(crate) fn parse(dll: &[u8], name: &[u8]) -> Result<Self> {
        Ok(match name {
            b"LoadLibraryW" if dll.eq_ignore_ascii_case(b"kernel32.dll") => Self::LoadLibraryW,
            b"CreateDialogParamW" if dll.eq_ignore_ascii_case(b"user32.dll") => {
                Self::CreateDialogParamW
            }
            b"DestroyWindow" if dll.eq_ignore_ascii_case(b"user32.dll") => Self::DestroyWindow,
            b"DialogBoxParamW" if dll.eq_ignore_ascii_case(b"user32.dll") => Self::DialogBoxParamW,
            b"EndDialog" if dll.eq_ignore_ascii_case(b"user32.dll") => Self::EndDialog,
            b"GetDlgItem" if dll.eq_ignore_ascii_case(b"user32.dll") => Self::GetDlgItem,
            b"GetWindowRect" if dll.eq_ignore_ascii_case(b"user32.dll") => Self::GetWindowRect,
            b"PostQuitMessage" if dll.eq_ignore_ascii_case(b"user32.dll") => Self::PostQuitMessage,
            b"ScreenToClient" if dll.eq_ignore_ascii_case(b"user32.dll") => Self::ScreenToClient,
            b"SendMessageW" if dll.eq_ignore_ascii_case(b"user32.dll") => Self::SendMessageW,
            b"SetWindowPos" if dll.eq_ignore_ascii_case(b"user32.dll") => Self::SetWindowPos,
            b"SetWindowTextW" if dll.eq_ignore_ascii_case(b"user32.dll") => Self::SetWindowTextW,
            b"ShowWindow" if dll.eq_ignore_ascii_case(b"user32.dll") => Self::ShowWindow,
            b"CreateBrushIndirect" if dll.eq_ignore_ascii_case(b"gdi32.dll") => {
                Self::CreateBrushIndirect
            }
            b"InitCommonControls" if dll.eq_ignore_ascii_case(b"comctl32.dll") => {
                Self::InitCommonControls
            }
            _ => return Err(Error::Import),
        })
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::LoadLibraryW => "LoadLibraryW",
            Self::CreateDialogParamW => "CreateDialogParamW",
            Self::DestroyWindow => "DestroyWindow",
            Self::DialogBoxParamW => "DialogBoxParamW",
            Self::EndDialog => "EndDialog",
            Self::GetDlgItem => "GetDlgItem",
            Self::GetWindowRect => "GetWindowRect",
            Self::PostQuitMessage => "PostQuitMessage",
            Self::ScreenToClient => "ScreenToClient",
            Self::SendMessageW => "SendMessageW",
            Self::SetWindowPos => "SetWindowPos",
            Self::SetWindowTextW => "SetWindowTextW",
            Self::ShowWindow => "ShowWindow",
            Self::CreateBrushIndirect => "CreateBrushIndirect",
            Self::InitCommonControls => "InitCommonControls",
        }
    }
}
