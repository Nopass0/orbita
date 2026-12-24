//! Strict, finite DEX subset. All input offsets are turned into owned
//! instructions, local method IDs or known framework calls before launch.
mod code;
mod read;

use super::{Error, Result};
use alloc::{string::String, vec::Vec};

const ACTIVITY: &str = "Landroid/app/Activity;";
const VIEW: &str = "Landroid/view/View;";
const TEXT: &str = "Landroid/widget/TextView;";
const BUTTON: &str = "Landroid/widget/Button;";
const LAYOUT: &str = "Landroid/widget/LinearLayout;";
const LISTENER: &str = "Landroid/view/View$OnClickListener;";
const STRING: &str = "Ljava/lang/String;";
const BUNDLE: &str = "(Landroid/os/Bundle;)V";
const ONE_VIEW: &str = "(Landroid/view/View;)V";
pub(super) const MAX_REGISTERS: usize = 48;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Node {
    Text,
    Button,
    Column,
    Row,
}
impl Node {
    pub(super) fn container(self) -> bool {
        matches!(self, Self::Column | Self::Row)
    }
    fn from_class(s: &str) -> Result<Self> {
        match s {
            TEXT => Ok(Self::Text),
            BUTTON => Ok(Self::Button),
            LAYOUT => Ok(Self::Column),
            _ => Err(Error::Framework),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Field {
    Int,
    View,
    String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Call {
    Local(usize),
    Construct(Node),
    BaseInit,
    BaseCreate,
    SetContent,
    Inflate,
    FindView,
    GetId,
    TextResource,
    TitleResource,
    GetString,
    SetOrientation,
    AddView,
    SetText,
    SetTitle,
    SetListener,
    ToString,
    SetSize,
    SetPadding,
    SetGravity,
    SetEnabled,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Op {
    Nop,
    Move(u8, u8),
    Result(u8),
    Return(Option<u8>),
    Const(u8, i32),
    Label(u8, u16),
    New(u8, Node),
    Cast(u8, Option<Node>),
    Neg(u8, u8),
    Field {
        store: bool,
        register: u8,
        actor: u8,
        field: u16,
    },
    Invoke {
        target: Call,
        argc: u8,
        args: [u8; 5],
    },
    Goto(u16),
    If {
        condition: u8,
        left: u8,
        right: Option<u8>,
        target: u16,
    },
    Math {
        operation: u8,
        dst: u8,
        left: u8,
        right: u8,
    },
    Literal {
        operation: u8,
        dst: u8,
        left: u8,
        right: i32,
    },
}

pub(super) struct Method {
    pub registers: u8,
    pub params: u8,
    pub ops: Vec<Op>,
}

pub(super) struct Program {
    pub strings: Vec<String>,
    pub resources: crate::resources::Resources,
    pub fields: Vec<Field>,
    pub methods: Vec<Option<Method>>,
    pub init: usize,
    pub create: usize,
    pub click: Option<usize>,
}

struct Ref {
    class: usize,
    name: usize,
    signature: usize,
}

struct Proto {
    descriptor: String,
    count: u8,
}

#[derive(Clone, Copy)]
struct Target {
    call: Call,
    argc: u8,
    is_static: bool,
    returns: bool,
}

impl Target {
    fn framework(owner: &str, own: bool, name: &str, p: &Proto) -> Result<Self> {
        use Call::*;
        let (call, is_static) = match (owner, name, p.descriptor.as_str()) {
            (ACTIVITY, "<init>", "()V") => (BaseInit, false),
            (ACTIVITY, "onCreate", BUNDLE) => (BaseCreate, false),
            (TEXT | BUTTON | LAYOUT, "<init>", "(Landroid/content/Context;)V") => {
                (Construct(Node::from_class(owner)?), false)
            }
            (ACTIVITY, "setContentView", ONE_VIEW) => (SetContent, false),
            (_, "setContentView", ONE_VIEW) if own => (SetContent, false),
            (_, "setTitle", "(Ljava/lang/CharSequence;)V") if own || owner == ACTIVITY => {
                (SetTitle, false)
            }
            (_, "setContentView", "(I)V") if own || owner == ACTIVITY => (Inflate, false),
            (_, "findViewById", "(I)Landroid/view/View;") if own || owner == ACTIVITY => {
                (FindView, false)
            }
            (_, "setTitle", "(I)V") if own || owner == ACTIVITY => (TitleResource, false),
            (_, "getString", "(I)Ljava/lang/String;")
                if own || owner == ACTIVITY || owner == "Landroid/content/Context;" =>
            {
                (GetString, false)
            }
            (TEXT | BUTTON | VIEW | LAYOUT, "getId", "()I") => (GetId, false),
            (TEXT | BUTTON, "setText", "(I)V") => (TextResource, false),
            (LAYOUT, "setOrientation", "(I)V") => (SetOrientation, false),
            (LAYOUT | "Landroid/view/ViewGroup;", "addView", ONE_VIEW) => (AddView, false),
            (TEXT | BUTTON, "setText", "(Ljava/lang/CharSequence;)V") => (SetText, false),
            (TEXT | BUTTON, "setTextSize", "(F)V") => (SetSize, false),
            (TEXT | BUTTON | LAYOUT | VIEW, "setPadding", "(IIII)V") => (SetPadding, false),
            (TEXT | BUTTON, "setGravity", "(I)V") => (SetGravity, false),
            (TEXT | BUTTON | VIEW, "setEnabled", "(Z)V") => (SetEnabled, false),
            (
                TEXT | BUTTON | VIEW,
                "setOnClickListener",
                "(Landroid/view/View$OnClickListener;)V",
            ) => (SetListener, false),
            ("Ljava/lang/Integer;", "toString", "(I)Ljava/lang/String;")
            | (STRING, "valueOf", "(I)Ljava/lang/String;") => (ToString, true),
            _ => return Err(Error::Framework),
        };
        Ok(Self {
            call,
            is_static,
            argc: p.count + u8::from(!is_static),
            returns: matches!(call, ToString | FindView | GetId | GetString),
        })
    }
}
