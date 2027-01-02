//! Strict, finite DEX subset. All input offsets are turned into owned
//! instructions, local method IDs or known framework calls before launch.
mod collections;
pub(crate) use collections::{
    BulkOp, EntryOp, GroupKind, GroupOp, IterOp, IterSource, ListOp, MapOp, ScalarKind, ScalarOp,
    SetOp,
};
mod bytes;
pub(crate) use bytes::{ByteOp, Encoding};
mod chars;
pub(crate) use chars::CharOp;
mod custom_view;
pub(crate) use custom_view::{CustomView, MotionRead, ViewCall};
mod decimal;
pub(crate) use decimal::{DecimalCall, DecimalOp};
mod catalog;
pub(crate) use catalog::{CatalogOp, Member};
mod camera;
pub(crate) use camera::CameraOp;
mod civil;
pub(crate) use civil::{CivilOp, Options as TimeOptions, TimeKind};
mod code;
mod lifecycle;
pub(crate) use lifecycle::{Phase, WindowOp};
mod looper;
pub(crate) use looper::LooperOp;

/// Operating-system time sources. Keep the two boot clocks distinct for
/// platforms with system suspend. Ordinary idle time counts on both.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Clock {
    /// UTC since 1970-01-01. May jump if the user sets the clock.
    Unix,
    /// Time since boot including system suspend (Android BOOTTIME).
    Elapsed,
    /// Time since boot excluding system suspend (Android MONOTONIC).
    Awake,
}

mod wide;
pub(crate) use wide::Long;
use wide::Widths;
mod display;
pub(crate) use display::{Attribute, DisplayOp};
mod installer;
pub(crate) use installer::InstallOp;
mod download;
pub(crate) use download::DownloadOp;
mod graphics;
pub(crate) use graphics::{DrawingConstant, DrawingOp, Graphic, GraphicMember};
mod java_uri;
pub(crate) use java_uri::{Component as JavaUriComponent, JavaUriOp};
mod regex;
pub(crate) use regex::RegexOp;
mod notifications;
pub(crate) use notifications::NotificationOp;
mod drops;
pub(crate) use drops::{CursorOp, DropOp};
mod intents;
pub(crate) use intents::{Navigation, OPEN_DOCUMENT, OPENABLE, UriPart, bundle::BundleOp};
mod keys;
mod listeners;
pub(crate) use keys::KeyOp;
mod files;
pub(crate) use files::{FileOp, Flavor};
mod network;
pub(crate) use network::NetworkOp;
mod power;
pub(crate) use power::PowerOp;
mod sensors;
pub(crate) use sensors::{SensorField, SensorOp};
mod vectors;
pub(crate) use vectors::VectorOp;
mod haptics;
pub(crate) use haptics::{HapticKind, HapticOp};
mod preferences;
pub(crate) use preferences::Access;
mod read;
#[cfg(any(unix, windows))]
pub use read::AndroidApi;
pub(crate) use read::SECTIONS;
#[cfg(any(test, feature = "stream-launch"))]
pub(crate) use read::bootstrap;
pub use read::{
    ActivityLinks, ArrayCall, ArrayLinks, ArrayMethod, ClassLocation, ConstructorLink, DexClass,
    DexIndex, DexMethod, InitialField, ModuleClass, ModuleLink, ProviderCode, SignedClassPath,
    SignedModules, SignedStartup, StartupClass,
};
pub(crate) use read::{Component, Fragment, FragmentOp, Startup};
mod web;
pub(crate) use web::WebCall;
mod spans;
pub(crate) use spans::SpanOp;
mod strings;
pub(crate) use strings::StringOp;

pub(crate) fn supported_version(bytes: &[u8]) -> bool {
    matches!(bytes, b"035\0" | b"037\0" | b"038\0" | b"039\0" | b"040\0")
}

use super::{Error, Result};
use alloc::{string::String, vec::Vec};

pub(super) const MAX_FIELDS: usize = 256;
const RESOURCES: &str = "Landroid/content/res/Resources;";
const CONTEXT: &str = "Landroid/content/Context;";
const LIST_ACTIVITY: &str = "Landroid/app/ListActivity;";
const AUTO: &str = "Landroid/widget/AutoCompleteTextView;";
const SPINNER: &str = "Landroid/widget/Spinner;";
const GRID: &str = "Landroid/widget/GridView;";
const ITEM_HANDLER: &str = "(Landroid/widget/AdapterView;Landroid/view/View;IJ)V";
const CHANGE_TEXT: &str = "(Ljava/lang/CharSequence;III)V";
const WATCHER: &str = "Landroid/text/TextWatcher;";
const SELECTION: &str = "Landroid/widget/AdapterView$OnItemSelectedListener;";
const ITEM_CLICK: &str = "Landroid/widget/AdapterView$OnItemClickListener;";
const LIST_VIEW: &str = "Landroid/widget/ListView;";
const LINEAR_PARAMS: &str = "Landroid/widget/LinearLayout$LayoutParams;";
const ADAPTER: &str = "Landroid/widget/ArrayAdapter;";
const STRING_ARRAY: &str = "[Ljava/lang/String;";
const LIST_HANDLER: &str = "(Landroid/widget/ListView;Landroid/view/View;IJ)V";
const APPLICATION: &str = "Landroid/app/Application;";
const ACTIVITY: &str = "Landroid/app/Activity;";
const VIEW: &str = "Landroid/view/View;";
const TEXT: &str = "Landroid/widget/TextView;";
const EDIT: &str = "Landroid/widget/EditText;";
const EDITABLE: &str = "Landroid/text/Editable;";
const CHAR_SEQUENCE: &str = "Ljava/lang/CharSequence;";
const BUTTON: &str = "Landroid/widget/Button;";
const CHECKBOX: &str = "Landroid/widget/CheckBox;";
const SEEK: &str = "Landroid/widget/SeekBar;";
const PROGRESS: &str = "Landroid/widget/ProgressBar;";
const SEEK_LISTENER: &str = "Landroid/widget/SeekBar$OnSeekBarChangeListener;";
const TRACK_SEEK: &str = "(Landroid/widget/SeekBar;)V";
const CHANGE_SEEK: &str = "(Landroid/widget/SeekBar;IZ)V";
const RADIO: &str = "Landroid/widget/RadioButton;";
const RADIO_GROUP: &str = "Landroid/widget/RadioGroup;";
const RADIO_LISTENER: &str = "Landroid/widget/RadioGroup$OnCheckedChangeListener;";
const CHANGE_RADIO: &str = "(Landroid/widget/RadioGroup;I)V";
const TOGGLE_BUTTON: &str = "Landroid/widget/ToggleButton;";
const SWITCH: &str = "Landroid/widget/Switch;";
const COMPOUND: &str = "Landroid/widget/CompoundButton;";
const CHECKED_LISTENER: &str = "Landroid/widget/CompoundButton$OnCheckedChangeListener;";
const ONE_CHANGE: &str = "(Landroid/widget/CompoundButton;Z)V";
const FRAME: &str = "Landroid/widget/FrameLayout;";
const SCROLL: &str = "Landroid/widget/ScrollView;";
const LAYOUT: &str = "Landroid/widget/LinearLayout;";
const DRAG_LISTENER: &str = "Landroid/view/View$OnDragListener;";
const LONG_LISTENER: &str = "Landroid/view/View$OnLongClickListener;";
const PREFERENCE_CLICK: &str = "Landroid/preference/Preference$OnPreferenceClickListener;";
const ONE_PREFERENCE: &str = "(Landroid/preference/Preference;)Z";
const LISTENER: &str = "Landroid/view/View$OnClickListener;";
const STRING: &str = "Ljava/lang/String;";
const BUNDLE: &str = "(Landroid/os/Bundle;)V";
const ONE_VIEW: &str = "(Landroid/view/View;)V";
pub(super) const ANDROID_LIST: u32 = 0x0102_000a;
pub(super) const MAX_REGISTERS: usize = 48;

// Methods inherited from Context may have the concrete receiver class
// as their DEX owner. Activity-only methods must check their own owner.
fn context_owner(owner: &str, own: bool) -> bool {
    own || matches!(owner, ACTIVITY | LIST_ACTIVITY | CONTEXT | APPLICATION)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Node {
    // Passive, zero-height View inflated from a weighted XML column only.
    Spacer,
    Text,
    Edit,
    Button,
    CheckBox,
    Switch,
    Radio,
    RadioGroup,
    ToggleButton,
    Seek,
    Progress,
    // Cast target only. The abstract base class cannot be instantiated.
    Compound,
    Frame,
    Column,
    Row,
    Scroll,
    List,
    Auto,
    Spinner,
    Grid,
    Web,
    Image,
}
impl Node {
    // Text labels can grow independently of the fixed-size native controls.
    pub(super) fn label_size(self, size: f32) -> f32 {
        size.clamp(10., if self == Self::Text { 96. } else { 42. })
    }
    pub(super) fn container(self) -> bool {
        matches!(
            self,
            Self::Frame
                | Self::Column
                | Self::Row
                | Self::Scroll
                | Self::List
                | Self::Grid
                | Self::RadioGroup
        )
    }
    pub(super) fn editable(self) -> bool {
        matches!(self, Self::Edit | Self::Auto)
    }
    pub(super) fn meter(self) -> bool {
        matches!(self, Self::Seek | Self::Progress)
    }
    pub(super) fn checkable(self) -> bool {
        matches!(
            self,
            Self::CheckBox | Self::Switch | Self::Radio | Self::ToggleButton
        )
    }
    fn from_class(s: &str) -> Result<Self> {
        match s {
            TEXT => Ok(Self::Text),
            EDIT => Ok(Self::Edit),
            BUTTON => Ok(Self::Button),
            CHECKBOX => Ok(Self::CheckBox),
            RADIO_GROUP => Ok(Self::RadioGroup),
            RADIO => Ok(Self::Radio),
            TOGGLE_BUTTON => Ok(Self::ToggleButton),
            SWITCH => Ok(Self::Switch),
            SEEK => Ok(Self::Seek),
            PROGRESS => Ok(Self::Progress),
            COMPOUND => Ok(Self::Compound),
            LAYOUT => Ok(Self::Column),
            FRAME => Ok(Self::Frame),
            SCROLL => Ok(Self::Scroll),
            AUTO => Ok(Self::Auto),
            SPINNER => Ok(Self::Spinner),
            GRID => Ok(Self::Grid),
            web::WEB => Ok(Self::Web),
            camera::IMAGE => Ok(Self::Image),
            LIST_VIEW => Ok(Self::List),
            _ => Err(Error::Framework),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FragmentField {
    MenuItem,
    String,
    View(Option<Node>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SlotType {
    Instance,
    Application,
    Context,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ApplicationNumber {
    Boolean,
    Int,
    Long,
}

impl ApplicationNumber {
    pub fn read(self) -> u8 {
        match self {
            Self::Boolean => 0x63,
            Self::Int => 0x60,
            Self::Long => 0x61,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SettingsField {
    Boolean,
    Int,
    Text,
}

impl SettingsField {
    fn read(self) -> u8 {
        match self {
            Self::Boolean => 0x63,
            Self::Int => 0x60,
            Self::Text => 0x62,
        }
    }
}

/// Objects a private static final reference may keep across calls. No handle
/// tied to an Activity event or OS permission is eligible.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Constant {
    Pattern,
    Set,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Field {
    Constant(Constant),
    Fragment(FragmentField),
    // A final Activity reference or a private per-instance slot.
    Instance(u8),
    CreatedInstance(u8),
    MemberInt(u8, u8),
    MutableInt(u8, u8),
    MemberInts(u8, u8),
    MemberLong(u8, u8),
    ProviderRecord(u8),
    ProviderFlag,
    ProviderAuthority,
    Utf8,
    RootLocale,
    UsLocale,
    DrawingConstant(DrawingConstant),
    GraphicMember(GraphicMember),
    Graphic(Graphic),
    Float,
    Package(Member),
    Configuration(Attribute),
    ArchiveUri,
    Static(i32),
    StaticLong(i64),
    StaticBoolean(bool),
    AppContext,
    ApplicationSlot(SlotType),
    // Cross-owner reads require both a public class and a public field.
    ApplicationNumber(ApplicationNumber, bool),
    ApplicationHandler(bool),
    SharedTask,
    Settings(SettingsField, bool),
    Device(crate::device::Property),
    Label(&'static str),
    Literal(u16),
    Strings(Option<u8>),
    Doubles(Option<u8>),
    Wide,
    Preferences,
    SensorManager,
    Sensor,
    SensorEvent(SensorField),
    FloatArray,
    WindowBrightness,
    Haptic(HapticKind),
    VibrationEffect,
    Time(TimeKind),
    Group(GroupKind),
    Int,
    ClientOwner,
    ListenerOwner,
    Handler,
    Runnable,
    WebCallback,
    CustomView,
    LayoutTopMargin,
    View,
    String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InstanceResult {
    Init,
    RecordInit,
    // Final argument is a literal null marker, never an object capability.
    Marker,
    Int,
    Boolean,
    Mutation,
}

impl InstanceResult {
    pub(crate) fn constructor(self) -> bool {
        matches!(self, Self::Init | Self::RecordInit | Self::Marker)
    }
}

pub(crate) const INSTANCE_FIELDS: usize = 4;
pub(crate) const INSTANCE_INTS: usize = 64;
pub(crate) const INSTANCES: usize = 12;

// The only admitted throw sites are uncaught terminal provider checks.
// No object, host error pointer or message escapes the current invocation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ProviderFailure {
    Null,
    State,
}

impl ProviderFailure {
    fn of(ty: &str) -> Option<Self> {
        match ty {
            "Ljava/lang/NullPointerException;" => Some(Self::Null),
            "Ljava/lang/IllegalStateException;" => Some(Self::State),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Call {
    Local(usize),
    CustomView(ViewCall),
    Instance(u8, u16, InstanceResult),
    ListenerInit(usize),
    Looper(LooperOp),
    Fragment(FragmentOp),
    Web(WebCall),
    Camera(CameraOp),
    Span(SpanOp),
    Catalog(CatalogOp),
    TypedInit,
    Display(DisplayOp),
    Power(PowerOp),
    Sensor(SensorOp),
    Vector(VectorOp),
    Haptic(HapticOp),
    GetRuntime,
    AvailableProcessors,
    Civil(CivilOp),
    Millis(Clock),
    Nanos(Clock),
    Network(NetworkOp),
    File(FileOp),
    Bytes(ByteOp),
    Character(CharOp),
    Decimal(DecimalCall),
    Group(GroupOp),
    Install(InstallOp),
    Download(DownloadOp),
    Notification(NotificationOp),
    Regex(RegexOp),
    JavaUri(JavaUriOp),
    Drawing(DrawingOp),
    Key(KeyOp),
    Initializer,
    DebugLog,
    Preferences(Access),
    Navigate(Navigation),
    Strings(StringOp),
    Construct(Node),
    ObjectInit,
    GetClass,
    ClassName,
    GetClassLoader,
    LoadClass,
    FactoryInit,
    ProviderInit,
    ProviderContext,
    ProviderAttach,
    FailureInit(ProviderFailure),
    FactorySuper(Component),
    FactoryHelper(usize),
    AppInit,
    AppAttach,
    AppCreate,
    BaseInit,
    FilledArray,
    FilledStrings,
    FilledInts,
    AdapterInit,
    SetAdapter,
    BindAdapter(Node),
    SetDropDown,
    WatchText,
    OnSelected,
    SelectPosition,
    SelectedPosition,
    SpinnerCount,
    OnItem,
    Format,
    Integer,
    IntegerValue,
    GetApplication,
    ApplicationContext,
    GetPackageName,
    GetResources,
    ResourceString,
    ResourceStringArray,
    ResourceFormat,
    Resolver,
    SecureSetting,
    GetService,
    CopyText,
    GetClip,
    NewClip,
    SetClip,
    MakeToast,
    MakeTextToast,
    ShowToast,
    SetLongListener,
    SetDragListener,
    Drop(DropOp),
    BaseCreate,
    BaseConfiguration,
    BasePhase(Phase),
    Window(WindowOp),
    GetWindowAttributes,
    SetWindowAttributes,
    SetContent,
    RequestWindowFeature,
    SetTheme,
    Inflate,
    GetInflater,
    InflateDetached,
    FindDescendant,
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
    SetSeekListener,
    Progress,
    Maximum,
    SetProgress,
    SetMaximum,
    Increment,
    SetRadioListener,
    SelectedRadio,
    CheckRadio,
    ClearRadio,
    SetCheckedListener,
    Checked,
    SetChecked,
    Toggle,
    ToString,
    LongString,
    SetSize,
    SetTextColor,
    SetBackground,
    SetAllCaps,
    SetPadding,
    LayoutInit,
    SetLayout,
    SetGravity,
    SetEnabled,
    SetVisibility,
    GetVisibility,
}

// Format 12x operations with one 32-bit word on each side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Unary {
    NegInt,
    NotInt,
    NegFloat,
    IntToFloat,
    FloatToInt,
    IntToByte,
    IntToChar,
    IntToShort,
}

/// Only identities that the verified package or the framework owns.
/// The Activity index is global to the package, including secondary DEX files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ClassId {
    Activity(usize),
    Defined(u8),
    Fragment,
    Application,
    Provider,
    FrameworkApplication,
    Class,
    String,
    Integer,
}

// These identities belong to the framework. A package resolver does not
// implement any of the Java APIs for editing a Dalvik search path.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum LoaderClass {
    Java,
    BaseDex,
    Dex,
    Path,
}

impl LoaderClass {
    fn resolve(name: &str) -> Option<Self> {
        Some(match name {
            "Ljava/lang/ClassLoader;" => Self::Java,
            "Ldalvik/system/BaseDexClassLoader;" => Self::BaseDex,
            "Ldalvik/system/DexClassLoader;" => Self::Dex,
            "Ldalvik/system/PathClassLoader;" => Self::Path,
            _ => return None,
        })
    }
}

// Only produced in the isolated primary-DEX compiler. Ordinary Activity
// validation and dispatch cannot consume any of these operations.
#[cfg(any(test, feature = "stream-launch"))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum StartupOp {
    Implements { dst: u8, object: u8, interface: u16 },
    Cast { object: u8, interface: u16 },
    Getter { object: u8, method: u16 },
    Allocate { dst: u8, kind: u16 },
    Catch(u8),
    Throw(u8, u16),
    ReadStatic { dst: u8, field: u16, opcode: u8 },
    ReadMember { dst: u8, receiver: u8, field: u16 },
    Range { first: u8, method: u16 },
    Store { src: u8, field: u16, opcode: u8 },
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Op {
    #[cfg(any(test, feature = "stream-launch"))]
    Startup(StartupOp),
    LoaderTest {
        dst: u8,
        object: u8,
        class: LoaderClass,
    },
    Nop,
    DiscardException(u8),
    Monitor {
        enter: bool,
        register: u8,
    },
    Move(u8, u8),
    Result(u8),
    WideResult(u8),
    WideReturn(u8),
    Long(Long),
    Return(Option<u8>),
    Const(u8, i32),
    Label(u8, u16),
    Platform(u8, &'static str),
    Device(u8, crate::device::Property),
    NewAdapter(u8),
    NewIntent(u8),
    NewBundle(u8),
    NewStyled(u8),
    NewColorSpan(u8),
    NewClient(u8),
    NewListener(u8, usize),
    StaticTask {
        store: bool,
        register: u8,
        // A constructor ID already relocated into the package method table.
        init: usize,
    },
    NewHandler(u8),
    NewFragment(u8),
    NewInstance(u8, u8),
    ProviderAuthority {
        dst: u8,
        actor: u8,
    },
    NewFailure(u8, ProviderFailure),
    ThrowFailure(u8),
    // Exact invoke-direct/range of (JJJ)V. Seven adjacent words including
    // the receiver. The usual non-range call stays bounded to five.
    RecordInit {
        first: u8,
        class: u8,
        method: u16,
    },
    ProviderField {
        register: u8,
        field: u16,
        store: bool,
    },
    NewLayout(u8),
    ReadListener {
        dst: u8,
        actor: u8,
        field: u16,
        init: usize,
    },
    NewTime(u8, TimeKind),
    NewTyped(u8),
    NewBuilder(u8),
    ComponentCast(u8, Component),
    Class(u8, ClassId),
    GetObject(u8, u8, u8),
    StaticArray(u8, u8),
    StaticDoubles(u8, u8),
    GetDouble(u8, u8, u8),
    Constant {
        store: bool,
        field: u16,
        register: u8,
    },
    StaticHandler {
        register: u8,
        field: u16,
        store: bool,
    },
    ApplicationNumber {
        store: bool,
        register: u8,
        field: u16,
    },
    SettingsField {
        store: bool,
        register: u8,
        field: u16,
    },
    SettingsContext {
        register: u8,
        field: u16,
    },
    StaticContext {
        store: bool,
        register: u8,
        field: u16,
    },
    NewArray(u8, u8),
    NewProjection(u8, u8),
    NewStringArray(u8, u8),
    // ContentResolver.query is an exact six-word invoke-virtual/range.
    Query(u8),
    OpenWrite(u8),
    NewSessionParams(u8),
    // Event-local arrays are disjoint from private instance storage.
    NewIntArray(u8, u8),
    PutArrayInt(u8, u8, u8),
    NewInts(u8, u8),
    PutInt(u8, u8, u8),
    NewGroup(u8, GroupKind),
    GroupCast(u8, GroupKind),
    StringArrayCast(u8),
    MapEntryCast(u8),
    IntegerCast(u8),
    StringCast(u8),
    NewBytes(u8, u8),
    NewChars(u8, u8),
    GetChar(u8, u8, u8),
    PutChar(u8, u8, u8),
    NewString(u8),
    NewBuffer(u8),
    Utf8(u8),
    RootLocale(u8),
    UsLocale(u8),
    GetByte(u8, u8, u8),
    PutByte(u8, u8, u8),
    PutObject(u8, u8, u8),
    ClipboardCast(u8),
    DownloadClass(u8),
    DownloadCast(u8),
    NewDownload(u8),
    NotificationClass(u8),
    NotificationCast(u8),
    NewJavaUri(u8),
    NewCustomView(u8),
    CustomCast(u8),
    LayoutTopMargin { reg: u8, actor: u8, write: bool },
    NewGraphic(u8, Graphic),
    GraphicCast(u8, Graphic),
    DrawingConstant(u8, DrawingConstant),
    GraphicAccess {
        reg: u8,
        actor: u8,
        member: GraphicMember,
        write: bool,
    },
    DrawRange(u8, DrawingOp),
    NewChannel(u8),
    NewNotificationBuilder(u8),
    NewPrivate(u8, Flavor),
    ConnectivityClass(u8),
    ConnectivityCast(u8),
    BatteryClass(u8),
    BatteryCast(u8),
    SensorClass(u8),
    SensorCast(u8),
    FloatArrayCast(u8),
    NewFloats(u8, u8),
    SensorRead { dst: u8, actor: u8, member: SensorField },
    HapticClass(u8, HapticKind),
    HapticCast(u8, HapticKind),
    NewFilter(u8),
    BitmapCast(u8),
    PackageCast(u8),
    CategoryCast(u8),
    DisplayRead {
        dst: u8,
        actor: u8,
        member: Attribute,
    },
    PackageRead {
        dst: u8,
        actor: u8,
        member: Member,
    },
    ArrayLength(u8, u8),
    GetInt(u8, u8, u8),
    New(u8, Node),
    Cast(u8, Option<Node>),
    Unary(Unary, u8, u8),
    Decimal(DecimalOp),
    CompareFloat {
        dst: u8,
        left: u8,
        right: u8,
        nan_greater: bool,
    },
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
    Case {
        register: u8,
        key: i32,
        target: u16,
    },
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

impl Op {
    fn branch_target(self) -> Option<u16> {
        match self {
            Self::Goto(target) | Self::If { target, .. } | Self::Case { target, .. } => {
                Some(target)
            }
            _ => None,
        }
    }
}

/// A single typed handler. Only a bounded decimal fallback may resume execution.
#[derive(Clone, Copy, Eq, PartialEq, Debug)]
pub(super) enum Fault {
    Io,
    Missing,
    NoActivity,
    NoPackage,
    // An exact lookup of the immutable manifest record. Internal errors
    // are not NameNotFoundException and must never reach its handler.
    OwnPackage,
    Number,
    // Describes a statically non-throwing local Context access. It
    // cannot intercept a service failure or any other Java exception.
    ContextSetup,
    /// Checked URI constructor failure. Never raised for OS errors.
    UriSyntax,
    /// A discard-only cleanup joins the existing Activity.finish tail.
    Finish,
}

#[derive(Clone, Copy, Eq, PartialEq, Debug)]
pub(super) struct Guard {
    pub first: u16,
    pub limit: u16,
    pub handler: u16,
    pub kind: Fault,
}

impl Guard {
    pub fn catches(self, ip: usize, error: Fault) -> bool {
        !matches!(self.kind, Fault::ContextSetup | Fault::OwnPackage | Fault::Finish)
            && self.first as usize <= ip
            && ip < self.limit as usize
            && (self.kind == error || (self.kind == Fault::Io && error == Fault::Missing))
    }
}

pub(super) struct Method {
    pub guard: Option<Guard>,
    pub registers: u8,
    pub params: u8,
    // Low slots of Java long arguments, counted from the first input.
    pub pairs: u8,
    pub ops: Vec<Op>,
}

/// Only a single, short Java identifier can name a local XML callback.
pub(crate) fn callback_name(name: &str) -> bool {
    let mut chars = name.bytes();
    let first = |c: u8| c.is_ascii_alphabetic() || matches!(c, b'_' | b'$');
    name.len() <= 96
        && chars.next().is_some_and(first)
        && chars.all(|c| first(c) || c.is_ascii_digit())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ListenerKind {
    Activity,
    Selection,
    Runnable,
    Document,
    Preference,
}

impl ListenerKind {
    pub(crate) fn screen(self) -> bool {
        matches!(self, Self::Activity | Self::Selection | Self::Runnable)
    }
}

pub(super) struct Listener {
    pub kind: ListenerKind,
    pub click: usize,
    // A checked D8 forwarding callback may enter its Activity body directly.
    pub direct: Option<usize>,
    pub class_init: Option<usize>,
    // For each final field, the constructor parameter from which it came.
    pub captures: Vec<(u16, u8)>,
}

pub(super) struct Program {
    #[cfg(any(
        test,
        target_os = "uefi",
        all(target_os = "none", target_arch = "aarch64")
    ))]
    pub image: Option<crate::native::Image>,
    pub device: crate::DeviceProfile,
    pub zone: crate::TimeZone,
    pub zone_lookup: Option<fn(&str) -> Option<crate::TimeZone>>,
    pub viewport: Option<crate::Viewport>,
    pub custom_view: Option<CustomView>,
    pub drawing_font: Option<crate::activity::CanvasFonts>,
    pub battery: Option<crate::Battery>,
    pub vibration_declared: bool,
    pub vibrator: Option<crate::Vibrator>,
    pub sensor_source: Option<crate::SensorSource>,
    pub network_access: bool,
    pub network: Option<crate::Network>,
    pub browser_callback: Option<String>,
    pub target_before_28: bool,
    pub listeners: alloc::collections::BTreeMap<usize, Listener>,
    pub strings: Vec<String>,
    pub package_name: String,
    pub catalog: Vec<crate::VisiblePackage>,
    pub reads_catalog: bool,
    pub reads_owner: bool,
    pub install_declared: bool,
    pub resources: crate::resources::Resources,
    pub fields: Vec<Field>,
    pub methods: Vec<Option<Method>>,
    // Per-method argument words requiring a byte[], int[], or char[] handle.
    // invokestatic slot -> (<clinit> slot, last non-null field assigned).
    pub data_initializers: alloc::collections::BTreeMap<usize, (usize, u16)>,
    pub array_inputs: alloc::collections::BTreeMap<usize, (u8, u8, u8)>,
    pub entry: usize,
    pub factory: Option<read::Factory>,
    pub provider: Option<read::Provider>,
    pub fragment: Option<Fragment>,
    pub fragment_name: Option<String>,
    pub application: Option<read::Application>,
    // Keyed by the unique constructor index of the owning Activity.
    pub xml_clicks:
        alloc::collections::BTreeMap<usize, alloc::collections::BTreeMap<String, usize>>,
    pub screens: alloc::collections::BTreeMap<usize, Screen>,
    // Sorted names from class_def, only for users of ClassLoader.loadClass.
    pub loader_names: Option<Vec<String>>,
    // At most eight names, needed by Class.getName and instantiateActivity.
    pub screen_names: Option<alloc::collections::BTreeMap<usize, String>>,
    pub arrays: Vec<Vec<u16>>,
    pub doubles: Vec<Vec<i64>>,
    pub persistent: bool,
    pub reads_source: bool,
    #[cfg(feature = "storage")]
    pub source: Option<orbita_fs::FileVersionView>,
    pub requires_internet: bool,
    pub camera_declared: bool,
    pub notices_declared: bool,
    pub web_alert: Option<usize>,
}

/// All handlers belong to exactly one validated Activity definition.
#[derive(Clone, Copy)]
pub(super) struct Screen {
    pub init: usize,
    pub create: usize,
    pub click: Option<usize>,
    pub change: Option<usize>,
    pub preference_change: Option<usize>,
    pub long_click: Option<usize>,
    pub drag: Option<usize>,
    pub list_click: Option<usize>,
    pub watcher: Option<[usize; 3]>,
    pub seek: Option<[usize; 3]>,
    pub radio: Option<usize>,
    pub selected: Option<usize>,
    pub item_click: Option<usize>,
    pub list_activity: bool,
    pub key_handlers: [Option<usize>; 2],
    pub permission_result: Option<usize>,
    pub activity_result: Option<usize>,
    pub configuration: Option<usize>,
    pub phases: [Option<usize>; Phase::COUNT],
    pub sensor_listener: Option<usize>,
    pub changes: u32,
    pub orientation: Option<u32>,
    pub manifest_slot: Option<usize>,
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
        if let Some(target) = read::fragment_import(owner, own, name, p) {
            return Ok(target);
        }
        if let Some(kind) = ProviderFailure::of(owner) {
            return if name == "<init>" && p.descriptor == "(Ljava/lang/String;)V" && p.count == 1 {
                Ok(Target {
                    call: Call::FailureInit(kind),
                    argc: 2,
                    is_static: false,
                    returns: false,
                })
            } else {
                Err(Error::Framework)
            };
        }
        if owner == read::PROVIDER {
            return read::provider_import(name, p);
        }
        if owner == read::FACTORY {
            return read::factory_import(name, p);
        }
        if let Some(target) = lifecycle::resolve(owner, own, name, p) {
            return Ok(target);
        }
        if let Some(target) = looper::resolve(owner, own, name, p) {
            return Ok(target);
        }
        if let Some(target) = spans::resolve(owner, name, p) {
            return Ok(target);
        }
        if let Some(target) = keys::resolve(owner, name, p) {
            return Ok(target);
        }
        if let Some(target) = collections::resolve(owner, name, p) {
            return Ok(target);
        }
        if let Some(target) = decimal::resolve(owner, name, p) {
            return Ok(target);
        }
        if let Some(target) = chars::resolve(owner, name, p) {
            return Ok(target);
        }
        if let Some(target) = bytes::resolve(owner, name, p) {
            return Ok(target);
        }
        if let Some(target) = files::resolve(owner, own, name, p) {
            return Ok(target);
        }
        if let Some(target) = network::resolve(owner, name, p) {
            return Ok(target);
        }
        if let Some(target) = vectors::resolve(owner, name, p) {
            return Ok(target);
        }
        if let Some(target) = sensors::resolve(owner, name, p) {
            return Ok(target);
        }
        if let Some(target) = haptics::resolve(owner, name, p) {
            return Ok(target);
        }
        if let Some(target) = power::resolve(owner, own, name, p) {
            return Ok(target);
        }
        if let Some(target) = java_uri::resolve(owner, name, p) {
            return Ok(target);
        }
        if let Some(target) = regex::resolve(owner, name, p) {
            return Ok(target);
        }
        if let Some(target) = notifications::resolve(owner, name, p) {
            return Ok(target);
        }
        if let Some(target) = installer::resolve(owner, name, p) {
            return Ok(target);
        }
        if let Some(target) = download::resolve(owner, name, p) {
            return Ok(target);
        }
        if own && name == "getTheme" && p.descriptor == "()Landroid/content/res/Resources$Theme;" {
            return display::resolve(ACTIVITY, name, p).ok_or(Error::Framework);
        }
        if let Some(target) = civil::resolve(owner, name, p) {
            return Ok(target);
        }
        if let Some(target) = display::resolve(owner, name, p) {
            return Ok(target);
        }
        if let Some(target) = catalog::resolve(owner, own, name, p) {
            return Ok(target);
        }
        if let Some(target) = graphics::resolve(owner, name, p) {
            return Ok(target);
        }
        if let Some(target) = camera::resolve(owner, own, name, p) {
            return Ok(target);
        }
        if let Some(target) = web::resolve(owner, name, p) {
            return Ok(target);
        }
        if let Some(op) = drops::resolve(owner, name, &p.descriptor) {
            return Ok(Self {
                call: Drop(op),
                argc: p.count + 1,
                is_static: false,
                returns: !p.descriptor.ends_with(")V"),
            });
        }
        if let Some((op, is_static)) = strings::resolve(owner, name, &p.descriptor) {
            return Ok(Self {
                call: Strings(op),
                argc: p.count + u8::from(!is_static),
                is_static,
                returns: !p.descriptor.ends_with(")V"),
            });
        }
        if let Some(op) = intents::resolve(owner, own, name, &p.descriptor) {
            let is_static = matches!(
                op,
                Navigation::ParseUri
                    | Navigation::CreateChooser
                    | Navigation::EncodeUri
                    | Navigation::DecodeUri
                    | Navigation::BuildRoot
                    | Navigation::BuildDocument
            );
            return Ok(Self {
                call: Navigate(op),
                argc: p.count + u8::from(!is_static),
                is_static,
                returns: !p.descriptor.ends_with(")V"),
            });
        }
        if let Some(access) = preferences::resolve(owner, own, name, &p.descriptor) {
            let is_static = matches!(access, Access::DefaultStore | Access::DefaultName);
            return Ok(Self {
                call: Preferences(access),
                argc: p.count + u8::from(!is_static),
                is_static,
                returns: !matches!(
                    access,
                    Access::Apply | Access::Register | Access::Unregister
                ),
            });
        }
        let (call, is_static) = match (owner, name, p.descriptor.as_str()) {
            ("Landroid/util/Log;", "d", "(Ljava/lang/String;Ljava/lang/String;)I") => {
                (DebugLog, true)
            }
            (LINEAR_PARAMS, "<init>", "(II)V" | "(IIF)V") => (LayoutInit, false),
            (
                VIEW | TEXT | BUTTON,
                "setLayoutParams",
                "(Landroid/view/ViewGroup$LayoutParams;)V",
            ) => (SetLayout, false),
            (ADAPTER, "<init>", "(Landroid/content/Context;I[Ljava/lang/Object;)V") => {
                (AdapterInit, false)
            }
            (ADAPTER, "setDropDownViewResource", "(I)V") => (SetDropDown, false),
            (SPINNER, "setSelection", "(I)V" | "(IZ)V") => (SelectPosition, false),
            (SPINNER, "getSelectedItemPosition", "()I") => (SelectedPosition, true),
            (SPINNER, "getCount", "()I") => (SpinnerCount, true),
            (AUTO | GRID | LIST_VIEW, "setAdapter", "(Landroid/widget/ListAdapter;)V")
            | (SPINNER, "setAdapter", "(Landroid/widget/SpinnerAdapter;)V") => {
                (BindAdapter(Node::from_class(owner)?), false)
            }
            (AUTO | EDIT | TEXT, "addTextChangedListener", "(Landroid/text/TextWatcher;)V") => {
                (WatchText, false)
            }
            (
                SPINNER,
                "setOnItemSelectedListener",
                "(Landroid/widget/AdapterView$OnItemSelectedListener;)V",
            ) => (OnSelected, false),
            (
                LIST_VIEW | GRID,
                "setOnItemClickListener",
                "(Landroid/widget/AdapterView$OnItemClickListener;)V",
            ) => (OnItem, false),
            (_, "setListAdapter", "(Landroid/widget/ListAdapter;)V")
                if own || owner == LIST_ACTIVITY =>
            {
                (SetAdapter, false)
            }
            (APPLICATION, "<init>", "()V") => (AppInit, false),
            (APPLICATION, "attachBaseContext", "(Landroid/content/Context;)V") => {
                (AppAttach, false)
            }
            (APPLICATION, "onCreate", "()V") => (AppCreate, false),
            (ACTIVITY | LIST_ACTIVITY, "<init>", "()V") => (BaseInit, false),
            ("Ljava/lang/Object;", "<init>", "()V") => (ObjectInit, false),
            ("Ljava/lang/Object;", "getClass", "()Ljava/lang/Class;") => (GetClass, false),
            ("Ljava/lang/Class;", "getName", "()Ljava/lang/String;") => (ClassName, false),
            (_, "getClassLoader", "()Ljava/lang/ClassLoader;") if context_owner(owner, own) => {
                (GetClassLoader, false)
            }
            ("Ljava/lang/ClassLoader;", "loadClass", "(Ljava/lang/String;)Ljava/lang/Class;") => {
                (LoadClass, false)
            }
            ("Ljava/lang/Integer;", "valueOf", "(I)Ljava/lang/Integer;") => (Integer, true),
            ("Ljava/lang/Integer;" | "Ljava/lang/Number;", "intValue", "()I") => (IntegerValue, false),
            (_, "getString", "(I[Ljava/lang/Object;)Ljava/lang/String;")
                if context_owner(owner, own) =>
            {
                (Format, false)
            }
            (_, "getPackageName", "()Ljava/lang/String;") if context_owner(owner, own) => {
                (GetPackageName, false)
            }
            (_, "getResources", "()Landroid/content/res/Resources;")
                if context_owner(owner, own) =>
            {
                (GetResources, false)
            }
            (RESOURCES, "getString", "(I)Ljava/lang/String;")
            | (RESOURCES, "getText", "(I)Ljava/lang/CharSequence;") => (ResourceString, false),
            (RESOURCES, "getStringArray", "(I)[Ljava/lang/String;") => (ResourceStringArray, false),
            (RESOURCES, "getString", "(I[Ljava/lang/Object;)Ljava/lang/String;") => {
                (ResourceFormat, false)
            }
            (_, "getApplication", "()Landroid/app/Application;")
                if own || matches!(owner, ACTIVITY | LIST_ACTIVITY) =>
            {
                (GetApplication, false)
            }
            (_, "getApplicationContext", "()Landroid/content/Context;")
                if context_owner(owner, own) =>
            {
                (ApplicationContext, false)
            }
            (_, "getContentResolver", "()Landroid/content/ContentResolver;")
                if context_owner(owner, own) =>
            {
                (Resolver, false)
            }
            (_, "getSystemService", "(Ljava/lang/String;)Ljava/lang/Object;")
                if context_owner(owner, own) =>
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
                "getPrimaryClip",
                "()Landroid/content/ClipData;",
            ) => (GetClip, false),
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
            (
                "Landroid/widget/Toast;",
                "makeText",
                "(Landroid/content/Context;Ljava/lang/CharSequence;I)Landroid/widget/Toast;",
            ) => (MakeTextToast, true),
            ("Landroid/widget/Toast;", "show", "()V") => (ShowToast, false),
            (
                TEXT | BUTTON | VIEW,
                "setOnLongClickListener",
                "(Landroid/view/View$OnLongClickListener;)V",
            ) => (SetLongListener, false),
            (
                TEXT | EDIT | BUTTON | VIEW,
                "setOnDragListener",
                "(Landroid/view/View$OnDragListener;)V",
            ) => (SetDragListener, false),
            (ACTIVITY | LIST_ACTIVITY, "onCreate", BUNDLE) => (BaseCreate, false),
            (ACTIVITY | LIST_ACTIVITY, "onConfigurationChanged", display::CALLBACK) => {
                (BaseConfiguration, false)
            }
            (
                TEXT | BUTTON | EDIT | CHECKBOX | SWITCH | SEEK | SPINNER | LAYOUT | SCROLL,
                "<init>",
                "(Landroid/content/Context;)V",
            ) => (Construct(Node::from_class(owner)?), false),
            (camera::IMAGE, "<init>", "(Landroid/content/Context;)V") => {
                (Construct(Node::Image), false)
            }
            (web::WEB, "<init>", "(Landroid/content/Context;)V") => (Construct(Node::Web), false),
            (_, "setTheme", "(I)V")
                if own || matches!(owner, ACTIVITY | LIST_ACTIVITY | CONTEXT) =>
            {
                (SetTheme, false)
            }
            (_, "requestWindowFeature", "(I)Z")
                if own || matches!(owner, ACTIVITY | LIST_ACTIVITY) =>
            {
                (RequestWindowFeature, false)
            }
            (ACTIVITY, "setContentView", ONE_VIEW) => (SetContent, false),
            (_, "setContentView", ONE_VIEW) if own => (SetContent, false),
            (_, "setTitle", "(Ljava/lang/CharSequence;)V") if own || owner == ACTIVITY => {
                (SetTitle, false)
            }
            (_, "setContentView", "(I)V") if own || owner == ACTIVITY => (Inflate, false),
            (_, "getLayoutInflater", "()Landroid/view/LayoutInflater;")
                if own || owner == ACTIVITY =>
            {
                (GetInflater, false)
            }
            (
                "Landroid/view/LayoutInflater;",
                "inflate",
                "(ILandroid/view/ViewGroup;Z)Landroid/view/View;",
            ) => (InflateDetached, false),
            (VIEW, "findViewById", "(I)Landroid/view/View;") => (FindDescendant, false),
            (_, "findViewById", "(I)Landroid/view/View;") if own || owner == ACTIVITY => {
                (FindView, false)
            }
            (_, "setTitle", "(I)V") if own || owner == ACTIVITY => (TitleResource, false),
            (_, "getString", "(I)Ljava/lang/String;")
            | (_, "getText", "(I)Ljava/lang/CharSequence;")
                if context_owner(owner, own) =>
            {
                (GetString, false)
            }
            (
                TEXT | BUTTON | EDIT | AUTO | COMPOUND | CHECKBOX | SWITCH | RADIO | TOGGLE_BUTTON
                | SEEK | PROGRESS | VIEW | LAYOUT,
                "getId",
                "()I",
            ) => (GetId, false),
            (
                TEXT | BUTTON | EDIT | AUTO | COMPOUND | CHECKBOX | SWITCH | RADIO | TOGGLE_BUTTON,
                "setText",
                "(I)V",
            ) => (TextResource, false),
            (
                TEXT | BUTTON | EDIT | AUTO | COMPOUND | CHECKBOX | SWITCH | RADIO | TOGGLE_BUTTON,
                "getText",
                "()Ljava/lang/CharSequence;",
            )
            | (EDIT | AUTO, "getText", "()Landroid/text/Editable;") => (GetText, false),
            (EDIT | AUTO | TEXT, "setSingleLine", "()V" | "(Z)V") => (SingleLine, false),
            (EDIT | AUTO | TEXT, "setInputType", "(I)V") => (InputType, false),
            (EDIT | AUTO | TEXT, "setHint", "(Ljava/lang/CharSequence;)V") => (SetHint, false),
            (EDIT | AUTO | TEXT, "setHint", "(I)V") => (HintResource, false),
            (EDIT | AUTO | TEXT, "getHint", "()Ljava/lang/CharSequence;") => (GetHint, false),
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
            (LAYOUT, "setGravity", "(I)V") => (SetGravity, false),
            (LAYOUT | SCROLL, "setBackgroundColor", "(I)V") => (SetBackground, false),
            (TEXT | BUTTON, "setAllCaps", "(Z)V") => (SetAllCaps, false),
            ("Landroid/view/Window;", "getAttributes", "()Landroid/view/WindowManager$LayoutParams;") => {
                (GetWindowAttributes, false)
            }
            ("Landroid/view/Window;", "setAttributes", "(Landroid/view/WindowManager$LayoutParams;)V") => {
                (SetWindowAttributes, false)
            }
            (TEXT | BUTTON, "setTextColor", "(I)V") => (SetTextColor, false),
            (
                LAYOUT | "Landroid/view/ViewGroup;",
                "addView",
                "(Landroid/view/View;Landroid/view/ViewGroup$LayoutParams;)V",
            ) => (AddView, false),
            (LAYOUT | SCROLL | "Landroid/view/ViewGroup;", "addView", ONE_VIEW) => (AddView, false),
            (
                TEXT | BUTTON | EDIT | AUTO | COMPOUND | CHECKBOX | SWITCH | RADIO | TOGGLE_BUTTON,
                "setText",
                "(Ljava/lang/CharSequence;)V",
            ) => (SetText, false),
            (
                TEXT | BUTTON | EDIT | AUTO | COMPOUND | CHECKBOX | SWITCH | RADIO | TOGGLE_BUTTON,
                "setTextSize",
                "(F)V",
            ) => (SetSize, false),
            (
                TEXT | BUTTON | EDIT | AUTO | COMPOUND | CHECKBOX | SWITCH | RADIO | TOGGLE_BUTTON
                | LAYOUT | VIEW,
                "setPadding",
                "(IIII)V",
            ) => (SetPadding, false),
            (
                TEXT | BUTTON | EDIT | AUTO | COMPOUND | CHECKBOX | SWITCH | RADIO | TOGGLE_BUTTON,
                "setGravity",
                "(I)V",
            ) => (SetGravity, false),
            (
                TEXT | BUTTON | EDIT | AUTO | COMPOUND | CHECKBOX | SWITCH | RADIO | TOGGLE_BUTTON
                | SEEK | PROGRESS | VIEW,
                "setEnabled",
                "(Z)V",
            ) => (SetEnabled, false),
            (
                TEXT | BUTTON | VIEW | COMPOUND | CHECKBOX | SWITCH | RADIO | TOGGLE_BUTTON,
                "setOnClickListener",
                "(Landroid/view/View$OnClickListener;)V",
            ) => (SetListener, false),
            (VIEW | FRAME | SCROLL | TEXT | BUTTON | LAYOUT, "setVisibility", "(I)V") => {
                (SetVisibility, false)
            }
            (VIEW | FRAME | SCROLL | TEXT | BUTTON | LAYOUT, "getVisibility", "()I") => {
                (GetVisibility, false)
            }
            (RADIO_GROUP, "getCheckedRadioButtonId", "()I") => (SelectedRadio, false),
            (RADIO_GROUP, "check", "(I)V") => (CheckRadio, false),
            (RADIO_GROUP, "clearCheck", "()V") => (ClearRadio, false),
            (
                RADIO_GROUP,
                "setOnCheckedChangeListener",
                "(Landroid/widget/RadioGroup$OnCheckedChangeListener;)V",
            ) => (SetRadioListener, false),
            (SEEK | PROGRESS, "getProgress", "()I") => (Progress, false),
            (SEEK | PROGRESS, "getMax", "()I") => (Maximum, false),
            (SEEK | PROGRESS, "setProgress", "(I)V") => (SetProgress, false),
            (SEEK | PROGRESS, "setMax", "(I)V") => (SetMaximum, false),
            (SEEK | PROGRESS, "incrementProgressBy", "(I)V") => (Increment, false),
            (
                SEEK,
                "setOnSeekBarChangeListener",
                "(Landroid/widget/SeekBar$OnSeekBarChangeListener;)V",
            ) => (SetSeekListener, false),
            (COMPOUND | CHECKBOX | SWITCH | RADIO | TOGGLE_BUTTON, "isChecked", "()Z") => {
                (Checked, false)
            }
            (COMPOUND | CHECKBOX | SWITCH | RADIO | TOGGLE_BUTTON, "setChecked", "(Z)V") => {
                (SetChecked, false)
            }
            (COMPOUND | CHECKBOX | SWITCH | RADIO | TOGGLE_BUTTON, "toggle", "()V") => {
                (Toggle, false)
            }
            (
                COMPOUND | CHECKBOX | SWITCH | RADIO | TOGGLE_BUTTON,
                "setOnCheckedChangeListener",
                "(Landroid/widget/CompoundButton$OnCheckedChangeListener;)V",
            ) => (SetCheckedListener, false),
            ("Ljava/lang/Integer;", "toString", "(I)Ljava/lang/String;")
            | (STRING, "valueOf", "(I)Ljava/lang/String;") => (ToString, true),
            ("Ljava/lang/Runtime;", "getRuntime", "()Ljava/lang/Runtime;") => (GetRuntime, true),
            ("Ljava/lang/Runtime;", "availableProcessors", "()I") => (AvailableProcessors, false),
            ("Ljava/lang/System;", "currentTimeMillis", "()J") => (Millis(Clock::Unix), true),
            ("Ljava/lang/System;", "nanoTime", "()J") => (Nanos(Clock::Awake), true),
            ("Landroid/os/SystemClock;", "uptimeMillis", "()J") => (Millis(Clock::Awake), true),
            ("Landroid/os/SystemClock;", "elapsedRealtime", "()J") => {
                (Millis(Clock::Elapsed), true)
            }
            ("Landroid/os/SystemClock;", "elapsedRealtimeNanos", "()J") => {
                (Nanos(Clock::Elapsed), true)
            }
            ("Ljava/lang/Long;", "toString", "(J)Ljava/lang/String;")
            | (STRING, "valueOf", "(J)Ljava/lang/String;") => (LongString, true),
            _ => return Err(Error::Framework),
        };
        Ok(Self {
            call,
            is_static,
            argc: p.count + u8::from(!is_static),
            returns: matches!(
                call,
                ToString
                    | DebugLog
                    | LongString
                    | GetRuntime
                    | GetWindowAttributes
                    | AvailableProcessors
                    | Millis(_)
                    | Nanos(_)
                    | GetClass
                    | ClassName
                    | GetClassLoader
                    | LoadClass
                    | Integer
                    | IntegerValue
                    | Format
                    | GetApplication
                    | ApplicationContext
                    | GetPackageName
                    | GetResources
                    | ResourceString
                    | ResourceStringArray
                    | ResourceFormat
                    | Resolver
                    | SecureSetting
                    | GetService
                    | GetClip
                    | NewClip
                    | MakeToast
                    | MakeTextToast
                    | GetInflater
                    | InflateDetached
                    | FindDescendant
                    | FindView
                    | RequestWindowFeature
                    | GetId
                    | GetVisibility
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
                    | SelectedRadio
                    | Progress
                    | Maximum
            ),
        })
    }
}
