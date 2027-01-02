//! Closed, single-instance View class verified alongside its Activity.
//! The callback is entered only by the renderer with a fresh native Canvas.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MotionRead {
    Action,
    PointerCount,
    Index,
    Id,
    X,
    Y,
    IndexedX,
    IndexedY,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ViewCall {
    Init(usize),
    ParentInit,
    Draw,
    ParentDraw,
    Size,
    ParentSize,
    Touch,
    ParentTouch,
    Motion(MotionRead),
    Post,
    Edit(usize),
    Width,
    Height,
    Invalidate,
    Background,
}

impl ViewCall {
    pub(super) fn accepts(self, code: u8) -> bool {
        match self {
            Self::Init(_) | Self::ParentInit => matches!(code, 0x70 | 0x76),
            Self::ParentDraw | Self::ParentSize | Self::ParentTouch => matches!(code, 0x6f | 0x75),
            Self::Draw | Self::Size | Self::Touch => false,
            _ => matches!(code, 0x6e | 0x74),
        }
    }
}

pub(crate) struct CustomView {
    pub init: usize,
    pub draw: usize,
    pub size: Option<usize>,
    pub touch: Option<usize>,
    pub fields: Vec<u16>,
    pub edits: Vec<usize>,
}

impl CustomView {
    pub(crate) fn owns(&self, field: u16) -> bool {
        self.fields.binary_search(&field).is_ok()
    }
}
