//! Strict, finite DEX subset. All input offsets are turned into owned
//! instructions, local method IDs or known framework calls before launch.
mod code;
mod intents;
pub(crate) use intents::Navigation;
mod preferences;
pub(crate) use preferences::Access;
mod read;

use super::{Error, Result};
use alloc::{string::String, vec::Vec};

const CONTEXT: &str = "Landroid/content/Context;";
const LIST_ACTIVITY: &str = "Landroid/app/ListActivity;";
const LIST_VIEW: &str = "Landroid/widget/ListView;";
const ADAPTER: &str = "Landroid/widget/ArrayAdapter;";
const STRING_ARRAY: &str = "[Ljava/lang/String;";
const LIST_HANDLER: &str = "(Landroid/widget/ListView;Landroid/view/View;IJ)V";
const ACTIVITY: &str = "Landroid/app/Activity;";
const VIEW: &str = "Landroid/view/View;";
const TEXT: &str = "Landroid/widget/TextView;";
const EDIT: &str = "Landroid/widget/EditText;";
const EDITABLE: &str = "Landroid/text/Editable;";
const CHAR_SEQUENCE: &str = "Ljava/lang/CharSequence;";
const BUTTON: &str = "Landroid/widget/Button;";
const CHECKBOX: &str = "Landroid/widget/CheckBox;";
const SWITCH: &str = "Landroid/widget/Switch;";
const COMPOUND: &str = "Landroid/widget/CompoundButton;";
const CHECKED_LISTENER: &str = "Landroid/widget/CompoundButton$OnCheckedChangeListener;";
const ONE_CHANGE: &str = "(Landroid/widget/CompoundButton;Z)V";
const SCROLL: &str = "Landroid/widget/ScrollView;";
const LAYOUT: &str = "Landroid/widget/LinearLayout;";
const LONG_LISTENER: &str = "Landroid/view/View$OnLongClickListener;";
const LISTENER: &str = "Landroid/view/View$OnClickListener;";
const STRING: &str = "Ljava/lang/String;";
const BUNDLE: &str = "(Landroid/os/Bundle;)V";
const ONE_VIEW: &str = "(Landroid/view/View;)V";
pub(super) const ANDROID_LIST: u32 = 0x0102_000a;
pub(super) const MAX_REGISTERS: usize = 48;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Node {
    Text,
    Edit,
    Button,
    CheckBox,
    Switch,
    // Cast target only. The abstract base class cannot be instantiated.
    Compound,
    Column,
    Row,
    Scroll,
    List,
}
impl Node {
    pub(super) fn container(self) -> bool {
        matches!(self, Self::Column | Self::Row | Self::Scroll | Self::List)
    }
    pub(super) fn checkable(self) -> bool {
        matches!(self, Self::CheckBox | Self::Switch)
    }
    fn from_class(s: &str) -> Result<Self> {
        match s {
            TEXT => Ok(Self::Text),
            EDIT => Ok(Self::Edit),
            BUTTON => Ok(Self::Button),
            CHECKBOX => Ok(Self::CheckBox),
            SWITCH => Ok(Self::Switch),
            COMPOUND => Ok(Self::Compound),
            LAYOUT => Ok(Self::Column),
            SCROLL => Ok(Self::Scroll),
            LIST_VIEW => Ok(Self::List),
            _ => Err(Error::Framework),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Field {
    Static(i32),
    Label(&'static str),
    Strings(Option<u8>),
    Preferences,
    Int,
    View,
    String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Call {
    Local(usize),
    Initializer,
    Preferences(Access),
    Navigate(Navigation),
    Construct(Node),
    ObjectInit,
    BaseInit,
    FilledArray,
    AdapterInit,
    SetAdapter,
    Format,
    Integer,
    ApplicationContext,
    Resolver,
    SecureSetting,
    GetService,
    CopyText,
    NewClip,
    SetClip,
    MakeToast,
    ShowToast,
    SetLongListener,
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
    GetText,
    SetHint,
    SingleLine,
    InputType,
    HintResource,
    GetHint,
    Snapshot,
    Length,
    IsEmpty,
    CharAt,
    CodePointCount,
    IsSpace,
    ContentEquals,
    SetTitle,
    SetListener,
    SetCheckedListener,
    Checked,
    SetChecked,
    Toggle,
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
    Platform(u8, &'static str),
    NewAdapter(u8),
    NewIntent(u8),
    Class(u8, usize),
    GetObject(u8, u8, u8),
    StaticArray(u8, u8),
    NewArray(u8, u8),
    PutObject(u8, u8, u8),
    ClipboardCast(u8),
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
    pub entry: usize,
    pub screens: alloc::collections::BTreeMap<usize, Screen>,
    pub arrays: Vec<Vec<u16>>,
    pub persistent: bool,
}

/// All handlers belong to exactly one validated Activity definition.
#[derive(Clone, Copy)]
pub(super) struct Screen {
    pub init: usize,
    pub create: usize,
    pub click: Option<usize>,
    pub change: Option<usize>,
    pub long_click: Option<usize>,
    pub list_click: Option<usize>,
    pub list_activity: bool,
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
        if let Some(op) = intents::resolve(owner, own, name, &p.descriptor) {
            return Ok(Self {
                call: Navigate(op),
                argc: p.count + 1,
                is_static: false,
                returns: !p.descriptor.ends_with(")V"),
            });
        }
        if let Some(access) = preferences::resolve(owner, own, name, &p.descriptor) {
            return Ok(Self {
                call: Preferences(access),
                argc: p.count + 1,
                is_static: false,
                returns: access != Access::Apply,
            });
        }
        let (call, is_static) = match (owner, name, p.descriptor.as_str()) {
            (ADAPTER, "<init>", "(Landroid/content/Context;I[Ljava/lang/Object;)V") => {
                (AdapterInit, false)
            }
            (_, "setListAdapter", "(Landroid/widget/ListAdapter;)V")
                if own || owner == LIST_ACTIVITY =>
            {
                (SetAdapter, false)
            }
            (ACTIVITY | LIST_ACTIVITY, "<init>", "()V") => (BaseInit, false),
            ("Ljava/lang/Object;", "<init>", "()V") => (ObjectInit, false),
            ("Ljava/lang/Integer;", "valueOf", "(I)Ljava/lang/Integer;") => (Integer, true),
            (_, "getString", "(I[Ljava/lang/Object;)Ljava/lang/String;")
                if own || matches!(owner, ACTIVITY | CONTEXT) =>
            {
                (Format, false)
            }
            (_, "getApplicationContext", "()Landroid/content/Context;")
                if own || matches!(owner, ACTIVITY | CONTEXT) =>
            {
                (ApplicationContext, false)
            }
            (_, "getContentResolver", "()Landroid/content/ContentResolver;")
                if own || matches!(owner, ACTIVITY | CONTEXT) =>
            {
                (Resolver, false)
            }
            (_, "getSystemService", "(Ljava/lang/String;)Ljava/lang/Object;")
                if own || matches!(owner, ACTIVITY | CONTEXT) =>
            {
                (GetService, false)
            }
            (
                "Landroid/provider/Settings$Secure;",
                "getString",
                "(Landroid/content/ContentResolver;Ljava/lang/String;)Ljava/lang/String;",
            ) => (SecureSetting, true),
            ("Landroid/text/ClipboardManager;", "setText", "(Ljava/lang/CharSequence;)V") => {
                (CopyText, false)
            }
            (
                "Landroid/content/ClipboardManager;",
                "setPrimaryClip",
                "(Landroid/content/ClipData;)V",
            ) => (SetClip, false),
            (
                "Landroid/content/ClipData;",
                "newPlainText",
                "(Ljava/lang/CharSequence;Ljava/lang/CharSequence;)Landroid/content/ClipData;",
            ) => (NewClip, true),
            (
                "Landroid/widget/Toast;",
                "makeText",
                "(Landroid/content/Context;II)Landroid/widget/Toast;",
            ) => (MakeToast, true),
            ("Landroid/widget/Toast;", "show", "()V") => (ShowToast, false),
            (
                TEXT | BUTTON | VIEW,
                "setOnLongClickListener",
                "(Landroid/view/View$OnLongClickListener;)V",
            ) => (SetLongListener, false),
            (ACTIVITY | LIST_ACTIVITY, "onCreate", BUNDLE) => (BaseCreate, false),
            (
                TEXT | BUTTON | EDIT | CHECKBOX | SWITCH | LAYOUT,
                "<init>",
                "(Landroid/content/Context;)V",
            ) => (Construct(Node::from_class(owner)?), false),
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
            (
                TEXT | BUTTON | EDIT | COMPOUND | CHECKBOX | SWITCH | VIEW | LAYOUT,
                "getId",
                "()I",
            ) => (GetId, false),
            (TEXT | BUTTON | EDIT | COMPOUND | CHECKBOX | SWITCH, "setText", "(I)V") => {
                (TextResource, false)
            }
            (
                TEXT | BUTTON | EDIT | COMPOUND | CHECKBOX | SWITCH,
                "getText",
                "()Ljava/lang/CharSequence;",
            )
            | (EDIT, "getText", "()Landroid/text/Editable;") => (GetText, false),
            (EDIT | TEXT, "setSingleLine", "()V" | "(Z)V") => (SingleLine, false),
            (EDIT | TEXT, "setInputType", "(I)V") => (InputType, false),
            (EDIT | TEXT, "setHint", "(Ljava/lang/CharSequence;)V") => (SetHint, false),
            (EDIT | TEXT, "setHint", "(I)V") => (HintResource, false),
            (EDIT | TEXT, "getHint", "()Ljava/lang/CharSequence;") => (GetHint, false),
            (
                STRING | EDITABLE | CHAR_SEQUENCE | "Ljava/lang/Object;",
                "toString",
                "()Ljava/lang/String;",
            ) => (Snapshot, false),
            (STRING | EDITABLE | CHAR_SEQUENCE, "length", "()I") => (Length, false),
            (STRING | EDITABLE | CHAR_SEQUENCE, "charAt", "(I)C") => (CharAt, false),
            (STRING, "isEmpty", "()Z") => (IsEmpty, false),
            (STRING, "codePointCount", "(II)I") => (CodePointCount, false),
            (STRING, "equals", "(Ljava/lang/Object;)Z") => (ContentEquals, false),
            ("Ljava/lang/Character;", "isWhitespace", "(C)Z") => (IsSpace, true),
            (LAYOUT, "setOrientation", "(I)V") => (SetOrientation, false),
            (LAYOUT | "Landroid/view/ViewGroup;", "addView", ONE_VIEW) => (AddView, false),
            (
                TEXT | BUTTON | EDIT | COMPOUND | CHECKBOX | SWITCH,
                "setText",
                "(Ljava/lang/CharSequence;)V",
            ) => (SetText, false),
            (TEXT | BUTTON | EDIT | COMPOUND | CHECKBOX | SWITCH, "setTextSize", "(F)V") => {
                (SetSize, false)
            }
            (
                TEXT | BUTTON | EDIT | COMPOUND | CHECKBOX | SWITCH | LAYOUT | VIEW,
                "setPadding",
                "(IIII)V",
            ) => (SetPadding, false),
            (TEXT | BUTTON | EDIT | COMPOUND | CHECKBOX | SWITCH, "setGravity", "(I)V") => {
                (SetGravity, false)
            }
            (TEXT | BUTTON | EDIT | COMPOUND | CHECKBOX | SWITCH | VIEW, "setEnabled", "(Z)V") => {
                (SetEnabled, false)
            }
            (
                TEXT | BUTTON | VIEW | COMPOUND | CHECKBOX | SWITCH,
                "setOnClickListener",
                "(Landroid/view/View$OnClickListener;)V",
            ) => (SetListener, false),
            (COMPOUND | CHECKBOX | SWITCH, "isChecked", "()Z") => (Checked, false),
            (COMPOUND | CHECKBOX | SWITCH, "setChecked", "(Z)V") => (SetChecked, false),
            (COMPOUND | CHECKBOX | SWITCH, "toggle", "()V") => (Toggle, false),
            (
                COMPOUND | CHECKBOX | SWITCH,
                "setOnCheckedChangeListener",
                "(Landroid/widget/CompoundButton$OnCheckedChangeListener;)V",
            ) => (SetCheckedListener, false),
            ("Ljava/lang/Integer;", "toString", "(I)Ljava/lang/String;")
            | (STRING, "valueOf", "(I)Ljava/lang/String;") => (ToString, true),
            _ => return Err(Error::Framework),
        };
        Ok(Self {
            call,
            is_static,
            argc: p.count + u8::from(!is_static),
            returns: matches!(
                call,
                ToString
                    | Integer
                    | Format
                    | ApplicationContext
                    | Resolver
                    | SecureSetting
                    | GetService
                    | NewClip
                    | MakeToast
                    | FindView
                    | GetId
                    | GetString
                    | GetText
                    | GetHint
                    | Snapshot
                    | Length
                    | CharAt
                    | CodePointCount
                    | IsEmpty
                    | IsSpace
                    | ContentEquals
                    | Checked
            ),
        })
    }
}
