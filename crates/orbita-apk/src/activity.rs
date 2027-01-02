//! A bounded application process in memory. Each event is transactional.
//! References are small indices into this Activity's own stores.
use crate::{
    Error, Result,
    dex::{Attribute, Call, ClassId, Field, MAX_REGISTERS, Node, Op, Program},
};
use Error::State as Bad;
use alloc::{
    string::{String, ToString},
    sync::Arc,
    vec,
    vec::Vec,
};

// Both the checked DEX literal and the final typed Intent must satisfy
// the same policy before the shell performs its own destination review.
pub(crate) fn preference_link(url: &str) -> bool {
    url.starts_with("https://") && !url.contains('#') && web::valid_url(url)
}

mod archives;
mod contexts;
mod fragments;
mod numbers;
pub use archives::{APK_MIME, ExternalIntent};
mod bitmap;
mod graphics;
pub use graphics::CanvasBitmap;
pub(crate) use graphics::CanvasFonts;
mod bytes;
mod chars;
mod decimal;
mod collections;
pub use bitmap::MediaBitmap;
mod catalog;
pub use catalog::VisiblePackage;
mod camera;
pub use camera::{CameraRequest, CameraThumbnail};
mod content;
pub use content::MediaRequest;
mod display;
mod brightness;
pub use display::Viewport;
mod documents;
mod download;
pub use download::Download;
mod regex;
pub(crate) mod notifications;
pub use notifications::{NotificationAction, NotificationChange, NotificationKey};
mod drops;
pub use drops::MAX_DROP_BYTES;
mod factory;
mod frame;
pub use frame::FrameLayout;
mod sensors;
mod vectors;
pub use sensors::{SensorChannels, SensorKind, SensorSample, SensorSource};
pub(crate) mod haptics;
pub use haptics::{Vibration, Vibrator};
pub(crate) mod files;
mod input;
mod instances;
mod installer;
mod intents;
mod java;
mod java_uri;
pub use intents::{BrowserReply, BrowserRoute, ShareText};
mod keys;
pub use keys::{KeyCode, KeyEvent, MAX_KEY_EVENTS};
mod layout;
mod custom_view;
pub use custom_view::TouchAction;
mod list;
mod listeners;
mod logging;
mod lifecycle;
mod saved;
mod looper;
mod meter;
#[cfg(any(
    test,
    feature = "stream-launch",
    target_os = "uefi",
    all(target_os = "none", target_arch = "aarch64")
))]
mod native;
pub(crate) mod network;
#[cfg(any(test, feature = "stream-launch"))]
pub(crate) mod prologue;
mod wide;
pub use network::Network;
#[cfg(test)]
mod picker_tests;
mod platform;
mod power;
mod processors;
mod civil;
mod time;
pub use power::{Battery, BatteryStatus};
pub(crate) mod preferences;
mod radio;
mod spans;
pub use spans::Foreground;
mod strings;
#[cfg(test)]
mod tests {
    mod beacon;
}
mod watchers;
mod web;
pub use input::TextInput;
pub use platform::Toast;
pub use preferences::Preferences;
pub use web::WebRequest;
pub(crate) const MAX_UNITS: u16 = 128;

pub(crate) const STEPS: usize = 4096;
const FRAMES: usize = 12;
const NODES: usize = crate::resources::MAX_NODES;

/// A concrete Android widget represented by a native Orbita control.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Widget {
    /// A system-controlled WebView. Empty until the user approves its origin.
    WebView,
    /// An ImageView for a confirmed system image or local Canvas bitmap.
    ImageView,
    /// A passive, XML-only View sharing unused vertical space.
    Spacer,
    /// An Android TextView.
    Text,
    /// A plain, single-line Android EditText.
    Edit,
    /// A CheckBox with its own state and an optional change listener.
    CheckBox,
    /// A Switch mapped to Orbita's theme-aware toggle.
    Switch,
    /// TextView provided by a read-only Android ArrayAdapter.
    ListRow,
    /// CheckedTextView supplied by a single or multiple choice adapter.
    ChoiceRow,
    /// Tap to expand/collapse the selected Spinner item.
    Spinner,
    /// A tile from an XML GridView with a simple TextView adapter.
    GridCell,
    /// RadioButton using single selection within its own RadioGroup.
    RadioButton,
    /// A two-state button with the app's own on and off labels.
    ToggleButton,
    /// A draggable SeekBar with integral positions.
    SeekBar,
    /// A read-only, determinate, horizontal ProgressBar.
    ProgressBar,
    /// An Android Button.
    Button,
}

/// Bounded projection of a visible Android view. A view has no access to
/// Orbita actions or the sign-in, package, notification or system controls.
#[derive(Debug, Clone, PartialEq)]
pub struct View {
    /// Native presentation primitive.
    pub kind: Widget,
    /// Application text, rendered as plain text only.
    pub text: String,
    /// Plain-text editing contract, present only for EditText.
    pub input: Option<TextInput>,
    /// Whether an Android listener can receive a click.
    pub interactive: bool,
    /// Long press is dispatched separately. Short taps cannot invoke it.
    pub long_press: bool,
    /// Current state of a CheckBox or Switch.
    pub checked: bool,
    /// Explicit Android text size in scaled pixels when provided.
    pub text_sp: Option<f32>,
    /// Explicit Android textStyle, if supplied by the layout.
    pub bold: Option<bool>,
    /// Bounded ImageView height in density-independent pixels.
    pub image_height: u16,
    /// Logical space outside this widget, excluded from its input region.
    pub margin_top: u16,
    /// Distance between consecutive baselines, in multiples of the line height.
    pub spacing: f32,
    /// Requested Android ARGB color. Renderers may adapt it for contrast.
    pub color: Option<u32>,
    /// Requested horizontal alignment.
    pub centered: bool,
    /// Align text to the right edge of the content area, inside margins.
    pub right_aligned: bool,
    /// Android left, top, right and bottom padding, in logical pixels.
    pub padding: [u16; 4],
    /// Share of spare vertical space for a weighted LinearLayout child.
    pub weight: f32,
    object: usize,
    frame: Option<frame::Layer>,
    columns: u8,
    meter: Option<(u16, u16)>,
    ems: u8,
}

impl View {
    /// Slider or progress-bar value and maximum. The minimum is zero.
    pub fn progress(&self) -> Option<(u16, u16)> {
        self.meter
    }
    /// Requested width for a short TextView label in a weighted row.
    /// Zero leaves the width to the row layout.
    pub fn ems(&self) -> u8 {
        self.ems
    }
    /// Stable control identity for this Activity only. Unlike its position in
    /// the current projection, this never changes when content is replaced.
    pub fn identity(&self) -> usize {
        self.object
    }
}

/// A running, foreground-only Android activity with private heap and fields.
pub struct Activity {
    program: Program,
    state: State,
    history: Vec<State>,
    closed: bool,
    views: Vec<View>,
    title: String,
}

impl Activity {
    pub(crate) fn new(program: Program, preferences: Preferences) -> Result<Self> {
        let mut intent = intents::Intent::new(program.entry);
        intent.main = true;
        Self::open(program, preferences, intent)
    }

    fn open(program: Program, preferences: Preferences, intent: intents::Intent) -> Result<Self> {
        let state = State::begin(&program, intent, preferences, None, None)?;
        if state.intent.incoming_text && state.pending.is_some() {
            return Err(Error::Framework);
        }
        let closed = matches!(
            state.pending,
            Some(intents::Action::Files { finished: true } | intents::Action::Finish)
        );
        let (views, title) = if closed {
            (Vec::new(), String::new())
        } else {
            state.visible(&program)?
        };
        Ok(Self {
            program,
            state,
            history: Vec::new(),
            closed,
            views,
            title,
        })
    }

    /// Layout order, including invisible FrameLayout cells that reserve
    /// space. Use View::is_visible before displaying application content.
    pub fn views(&self) -> &[View] {
        &self.views
    }

    /// Views in visual rows. Horizontal LinearLayout children have
    /// equal weight and carry the same stable indices as in views().
    pub fn rows(&self) -> impl Iterator<Item = &[View]> {
        let mut rest = self.views.as_slice();
        core::iter::from_fn(move || {
            let count = usize::from(rest.first()?.columns);
            let (row, next) = rest.split_at(count);
            rest = next;
            Some(row)
        })
    }

    /// Insets declared by a root LinearLayout. Standalone views provide
    /// their own insets directly through View::padding.
    pub fn insets(&self) -> [u16; 4] {
        self.state
            .display_root()
            .ok()
            .and_then(|i| self.state.objects.get(i))
            .filter(|o| o.kind.container())
            .map_or([0; 4], |o| o.padding)
    }

    /// ARGB fill of the visible root layout, clipped to untrusted content.
    pub fn content_background(&self) -> Option<u32> {
        let root = self.state.display_root().ok()?;
        self.state.objects.get(root)?.background
    }

    /// Horizontal and vertical alignment within the current root layout.
    pub fn column_gravity(&self) -> Option<(f32, f32)> {
        let root = self.state.display_root().ok()?;
        let gravity = self.state.objects.get(root)?.gravity?;
        let position = |axis| match axis {
            1 => 0.5,
            5 => 1.,
            _ => 0.,
        };
        Some((position(gravity & 7), position(gravity >> 4)))
    }

    /// Native application colors. None keeps the system-selected palette.
    pub fn window_theme(&self) -> Option<crate::WindowTheme> {
        self.state.theme
    }

    /// Optional title set by Activity.setTitle.
    pub fn title(&self) -> &str {
        &self.title
    }

    /// Window label with the current Activity's title policy. The shell
    /// owns its back button and Android badge regardless of this value.
    pub fn window_title<'a>(&'a self, label: &'a str) -> &'a str {
        if self.state.no_title {
            ""
        } else if self.title.is_empty() {
            label
        } else {
            &self.title
        }
    }

    /// Toggle checkable controls before dispatching their click. Change
    /// listeners share the same execution budget. A failed callback leaves
    /// the previous fields, selection and visible controls untouched.
    pub fn click(&mut self, index: usize) -> Result<()> {
        self.tap(index, None, false)
    }

    /// Dispatch a foreground tap and return an optional ACTION_VIEW request.
    /// URI text is untrusted. The caller must validate the destination and
    /// require separate user consent before opening a browser. No URI grant,
    /// network access, filesystem operation or automatic download is implied.
    pub fn click_for_link(&mut self, index: usize) -> Result<Option<Arc<str>>> {
        let mut request = None;
        self.tap(index, Some(&mut request), false)?;
        match request {
            Some(ExternalIntent::Browser(uri)) => Ok(Some(uri)),
            Some(_) => Err(Bad),
            None => Ok(None),
        }
    }

    /// Return a request only from this tap. The caller must still check the
    /// exact package and obtain consent for the requested external action.
    pub fn click_for_handoff(&mut self, index: usize) -> Result<Option<ExternalIntent>> {
        let mut request = None;
        self.tap(index, Some(&mut request), true)?;
        Ok(request)
    }

    fn tap(
        &mut self,
        index: usize,
        output: Option<&mut Option<ExternalIntent>>,
        allow_handoff: bool,
    ) -> Result<()> {
        self.state.vibration = None;
        if !self.resumed() || self.notification_request().is_some() || self.state.camera.pending.is_some() || self.state.media.is_some() {
            return Err(Bad);
        }
        let view = self.views.get(index).filter(|v| v.interactive).ok_or(Bad)?;
        let mut state = self.state.clone();
        let mut budget = Budget::new(&state)?;
        let p = &self.program;
        let target = view.object;
        budget.gesture = true;
        if view.kind == Widget::SeekBar {
            return Err(Bad);
        }
        if state.object(target)?.kind == Node::Spinner {
            let open = !state.object(target)?.expanded;
            state.close_pickers();
            state.objects[target].expanded = open;
            return self.publish(state);
        }
        if let Some((parent, _)) = state.object(target)?.list_item
            && state.object(parent)?.kind == Node::Auto
        {
            let text = state.object(target)?.text.text(p, &state)?;
            state.change_text(p, parent, &text, false)?;
            return self.publish(state);
        }
        if let Some(frame) = state.list_click(p, target, &mut budget)? {
            state.run(p, frame, &mut budget)?;
        }
        if state.object(target)?.kind.checkable()
            && let Some(frame) = state.set_checked(p, target, None)?
        {
            state.run(p, frame, &mut budget)?;
        }
        state.save_setting(p, target, &mut budget)?;
        if let Some(handler) = &state.object(target)?.listener {
            let frame = handler.frame(p, &state, target, &mut budget)?;
            let result = state.run(p, frame, &mut budget)?;
            if p.fragment.is_some_and(|page| page.view.is_none())
                && (result != Some(Value::Int(1))
                    || !matches!(state.pending, Some(intents::Action::View(_))))
            {
                return Err(Bad);
            }
        }
        // Publishing startActivity can enter the child immediately. Finish
        // the parent's event first, including its exclusive ring-3 mapping.
        drop(budget);
        if let Some(output) = output {
            let action = match state.pending.as_ref() {
                Some(intents::Action::View(uri)) => Some(ExternalIntent::Browser(Arc::clone(uri))),
                Some(intents::Action::Download(request)) if allow_handoff => {
                    Some(ExternalIntent::Download(request.clone()))
                }
                Some(intents::Action::ShareText(text))
                    if allow_handoff && self.history.iter().all(|s| s.intent.can_share()) =>
                {
                    Some(ExternalIntent::ShareText(text.clone()))
                }
                Some(intents::Action::ReviewArchive) if allow_handoff => {
                    Some(ExternalIntent::ReviewArchive)
                }
                _ => None,
            };
            if let Some(action) = action {
                state.pending = None;
                state.revoke_archive();
                // Only deliver the request after successful publication.
                self.publish(state)?;
                *output = Some(action);
                return Ok(());
            }
        }
        self.publish(state)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
enum Value {
    Install(installer::Ref),
    Motion(TouchAction, [u32; 2]),
    // Opaque identities scoped to the verified package's startup.
    Factory,
    Provider,
    ProviderInfo,
    ProviderAuthority,
    #[cfg(feature = "stream-launch")]
    ProviderText(u8),
    #[cfg(feature = "stream-launch")]
    DefaultTimeZone,
    #[cfg(feature = "stream-launch")]
    FormatKey(u8),
    #[cfg(feature = "stream-launch")]
    FormatKeyArray(u8),
    #[cfg(feature = "stream-launch")]
    DateFormat(u8),
    #[cfg(feature = "stream-launch")]
    DatePrinter,
    #[cfg(feature = "stream-launch")]
    DateSymbols,
    #[cfg(feature = "stream-launch")]
    DateWords(u8),
    #[cfg(feature = "stream-launch")]
    DateOffset,
    #[cfg(feature = "stream-launch")]
    DateBuilder,
    #[cfg(feature = "stream-launch")]
    DateToken(usize),
    #[cfg(feature = "stream-launch")]
    DateLiteral(usize),
    #[cfg(feature = "stream-launch")]
    DateRule(usize),
    #[cfg(feature = "stream-launch")]
    DateMonth(u8),
    #[cfg(feature = "stream-launch")]
    RuleList,
    #[cfg(feature = "stream-launch")]
    RuleArray,
    #[cfg(feature = "stream-launch")]
    ParserLocale,
    #[cfg(feature = "stream-launch")]
    ParserPattern,
    #[cfg(feature = "stream-launch")]
    ParserCaches,
    #[cfg(feature = "stream-launch")]
    ParserStrategy(u8),
    #[cfg(feature = "stream-launch")]
    DateParser,
    #[cfg(feature = "stream-launch")]
    ParserCalendar,
    #[cfg(feature = "stream-launch")]
    ParserDate,
    #[cfg(feature = "stream-launch")]
    ParserList,
    #[cfg(feature = "stream-launch")]
    ParserMatcher,
    #[cfg(feature = "stream-launch")]
    ParserCopy(u8),
    #[cfg(feature = "stream-launch")]
    ParserLiteral(u16),
    #[cfg(feature = "stream-launch")]
    ParserArray,
    #[cfg(feature = "stream-launch")]
    ParserCompiled,
    Failure(crate::dex::ProviderFailure, Option<u16>),
    PackageLoader,
    Inflater,
    Fragment,
    Preference(u8),
    Menu,
    MenuInflater,
    MenuItem(u8),
    FragmentManager,
    FragmentTransaction,
    This,
    Application,
    // Opaque Context passed to Application.attachBaseContext only.
    BaseContext,
    Group(crate::dex::GroupKind, u8),
    MapView(collections::MapView, u8),
    MapEntry(u8, u8, u16),
    Iterator(u8),
    WebSettings(usize),
    WebClient,
    Listener(u8),
    JavaRuntime,
    #[cfg(feature = "stream-launch")]
    StreamField(u8),
    #[cfg(feature = "stream-launch")]
    StreamArray,
    #[cfg(feature = "stream-launch")]
    AtomicField,
    #[cfg(feature = "stream-launch")]
    AtomicAccessor,
    #[cfg(feature = "stream-launch")]
    AtomicMember(u8),
    #[cfg(feature = "stream-launch")]
    ConcurrentMap(u8),
    #[cfg(feature = "stream-launch")]
    MapBuckets,
    #[cfg(feature = "stream-launch")]
    MapNode(u8),
    #[cfg(feature = "stream-launch")]
    FormatCache,
    MainLooper,
    NewHandler(u32),
    Handler(u32),
    Layout(u8),
    JsResult,
    PermissionNames,
    GrantResults(bool),
    CameraIntent,
    Selection,
    CameraExtras,
    CameraBitmap,
    MediaBitmap,
    Key(KeyEvent, u16),
    Resources,
    Metrics,
    Theme,
    Time(crate::dex::TimeKind, u8),
    Typed(u8),
    Configuration,
    Window,
    WindowAttributes,
    Locale,
    PackageName,
    PackageManager,
    InstalledPackages,
    PackageInfo(u8),
    ApplicationInfo(u8),
    Class(ClassId),
    ClassName(ClassId),
    Intent(u8),
    Bundle(u8),
    Styled(u8),
    ColorSpan(u8),
    Uri(u8),
    JavaUri(u8),
    Graphic(crate::dex::Graphic, u8),
    DrawingConstant(crate::dex::DrawingConstant),
    Document(documents::Folder),
    ArchiveUri,
    ArchivePath,
    FileHandler,
    Builder(u8),
    Transfer(drops::Ref),
    CurrentIntent,
    Int(i32),
    // Full values live only in the pending result. Register pairs have
    // distinct tags, never references or standalone Java ints.
    Long(i64),
    Low(u32),
    High(u32),
    Object(usize),
    Instance(u8),
    Ints(u8),
    String(u16),
    Number(i32),
    Integer(i32),
    Real(u8),
    Platform(&'static str),
    Array(u8),
    StringArray(u8),
    Projection(u8),
    // A fresh, mutable String[] with event-local identity, never a File[]
    // or a handle to the package's immutable resource table.
    ResourceArray(u8),
    Bytes(u8),
    Chars(u8),
    IntArray(u8),
    NewString(u8),
    Buffer(u8),
    Utf8,
    RootLocale,
    UsLocale,
    Adapter(u8),
    Strings(u8),
    Doubles(u8),
    Store(u8),
    Editor(u8),
    Clipboard,
    DownloadClass,
    DownloadManager,
    DownloadRequest,
    NotificationClass,
    NotificationManager,
    Pattern(u8),
    Matcher(u8),
    Notification(u8),
    NoticeNames,
    Private(u8),
    // An immutable File[] or String[] and its per-event File identity.
    Directory(u8),
    ListedFile(u8, u8),
    ConnectivityClass,
    ConnectivityManager,
    Network(Network),
    NetworkInfo(Network),
    Capabilities(Network),
    BatteryClass,
    BatteryManager,
    SensorClass,
    SensorManager,
    Sensor(SensorKind),
    SensorEvent,
    SensorValues,
    Floats(u8),
    HapticClass(crate::dex::HapticKind),
    Haptic(crate::dex::HapticKind),
    VibrationEffect(u32, Vibration),
    BatteryFilter(u8),
    BatterySnapshot(Option<Battery>),
    Resolver,
    Clip(u8),
    ClipItem(u8),
    Toast(u8),
    Resource(u16),
    Editable(usize),
    Input(u16),
    Empty,
}
impl Value {
    fn int(self) -> Result<i32> {
        if let Self::Int(n) = self {
            Ok(n)
        } else {
            Err(Bad)
        }
    }
    fn object(self) -> Result<usize> {
        if let Self::Object(i) = self {
            Ok(i)
        } else {
            Err(Bad)
        }
    }
    fn text(self, p: &Program, state: &State) -> Result<String> {
        Ok(self.non_null().string_ref(p, state)?.into_owned())
    }
    fn matches(self, kind: Field) -> bool {
        if let (Self::Graphic(actual, _), Field::Graphic(expected)) = (self, kind) {
            return actual == expected;
        }
        if let (Self::Haptic(actual), Field::Haptic(expected)) = (self, kind) {
            return actual == expected;
        }
        if let (Self::Time(owner, _), Field::Time(expected)) = (self, kind) {
            return owner == expected;
        }
        if let (Self::Group(owner, _), Field::Group(expected)) = (self, kind) {
            use crate::dex::GroupKind::{HashMap, HashSet, LinkedHashMap, LinkedHashSet};
            return owner == expected
                || matches!(
                    (owner, expected),
                    (LinkedHashMap, HashMap) | (LinkedHashSet, HashSet)
                );
        }
        matches!(
            (self, kind),
            (Self::Int(0), _)
                | (Self::SensorManager, Field::SensorManager)
                | (Self::Floats(_), Field::FloatArray)
                | (Self::Sensor(_), Field::Sensor)
                | (Self::ArchiveUri, Field::ArchiveUri)
                | (Self::VibrationEffect(..), Field::VibrationEffect)
                | (Self::Int(_), Field::Int | Field::Float)
                | (Self::This, Field::ClientOwner)
                | (Self::Object(_), Field::View | Field::CustomView)
                | (Self::Store(_), Field::Preferences)
                | (Self::Handler(_), Field::Handler)
                | (
                    Self::PackageName
                        | Self::ProviderAuthority
                        | Self::ClassName(_)
                        | Self::Platform(_)
                        | Self::Number(_)
                        | Self::String(_)
                        | Self::Resource(_)
                        | Self::Input(_)
                        | Self::Empty,
                    Field::String
                )
        )
    }
}

#[derive(Clone)]
struct Object {
    kind: Node,
    frame: Option<(usize, crate::resources::FrameParams)>,
    id: i32,
    ready: bool,
    // Only the unconsumed root returned by LayoutInflater.
    detached: bool,
    text: Value,
    hint: Value,
    max_units: u16,
    children: Vec<usize>,
    list_item: Option<(usize, u8)>,
    picker: crate::resources::Picker,
    meter: crate::resources::Meter,
    tracking: bool,
    toggle: Option<[u16; 2]>,
    ems: u8,
    watcher: bool,
    item_listener: bool,
    selection: Option<Arc<listeners::Bound>>,
    expanded: bool,
    filtered: bool,
    listener: Option<listeners::Click>,
    long_listener: bool,
    drag_listener: bool,
    change_listener: bool,
    checked: bool,
    broadcasting: bool,
    enabled: bool,
    padding: [u16; 4],
    weight: f32,
    centered: bool,
    right_aligned: bool,
    size: Option<f32>,
    bold: Option<bool>,
    image_height: u16,
    margin_top: u16,
    drawing: Option<u8>,
    spacing: f32,
    color: Option<u32>,
    background: Option<u32>,
    all_caps: bool,
    gravity: Option<u8>,
}
impl Object {
    fn new(kind: Node) -> Self {
        Self {
            kind,
            frame: None,
            id: -1,
            ready: false,
            detached: false,
            text: Value::Int(0),
            hint: Value::Int(0),
            max_units: MAX_UNITS,
            children: Vec::new(),
            list_item: None,
            picker: Default::default(),
            meter: Default::default(),
            tracking: false,
            toggle: None,
            ems: 0,
            watcher: false,
            item_listener: false,
            selection: None,
            expanded: false,
            filtered: false,
            listener: None,
            long_listener: false,
            drag_listener: false,
            change_listener: false,
            checked: false,
            broadcasting: false,
            enabled: true,
            padding: [0; 4],
            weight: 0.,
            centered: kind == Node::Button,
            right_aligned: false,
            size: None,
            bold: None,
            image_height: 192,
            margin_top: 0,
            drawing: None,
            spacing: 1.,
            color: None,
            background: None,
            all_caps: false,
            gravity: None,
        }
    }
}

#[derive(Clone)]
struct State {
    fragments: fragments::Manager,
    factory: Option<factory::Phase>,
    provider: Option<factory::ProviderPhase>,
    clocks: civil::Clocks,
    groups: collections::Groups,
    regex: regex::Patterns,
    graphics: graphics::Store,
    custom_view: Option<custom_view::Instance>,
    instances: Vec<instances::Instance>,
    listener_owner: Option<Arc<()>>,
    shared_tasks: Vec<Arc<listeners::Bound>>,
    main_queue: looper::Queue,
    web: web::WebState,
    camera: camera::CameraState,
    notices: notifications::Delivery,
    sensors: sensors::Session,
    vectors: vectors::Store,
    vibration: Option<Vibration>,
    effect_serial: u32,
    keys: keys::Keys,
    media: Option<MediaRequest>,
    media_view: Option<usize>,
    screen: crate::dex::Screen,
    configured: Option<Viewport>,
    intent: intents::Intent,
    pending: Option<intents::Action>,
    tickets: installer::Tickets,
    preferences: Preferences,
    stores: Vec<String>,
    // One listener identity, the foreground Activity, per private store.
    preference_listeners: [bool; preferences::MAX_STORES],
    fields: Vec<Value>,
    contexts: contexts::Slots,
    numbers: numbers::Values,
    objects: Vec<Object>,
    inputs: Vec<Arc<str>>,
    private_clip: Option<String>,
    toast: Option<Toast>,
    toast_count: u8,
    content: Option<usize>,
    title: Option<Value>,
    no_title: bool,
    theme: Option<crate::WindowTheme>,
    initialized: bool,
    // Application.attachBaseContext finishes before Activity construction.
    application_bound: bool,
    application_creating: bool,
    attached: bool,
    created: bool,
    resumed: bool,
    keep_screen_on: bool,
    brightness: brightness::Request,
}

struct Budget {
    #[cfg(any(
        test,
        target_os = "uefi",
        all(target_os = "none", target_arch = "aarch64")
    ))]
    executor: Option<alloc::boxed::Box<dyn crate::native::Executor>>,
    #[cfg(test)]
    reservation: Option<Arc<()>>,
    clocks: u64,
    groups: [bool; collections::SLOTS],
    regex: regex::Event,
    graphics: graphics::Event,
    iteration: collections::Iteration,
    steps: usize,
    text_bytes: usize,
    boxed_numbers: Vec<decimal::Boxed>,
    arrays: Vec<Vec<Value>>,
    bytes: Vec<Vec<u8>>,
    chars: Vec<Vec<u16>>,
    reusable: Option<Value>,
    dispatching: bool,
    int_arrays: Vec<Vec<i32>>,
    buffers: Vec<Option<Vec<u8>>>,
    strings: u8,
    handlers: Vec<listeners::Pending>,
    starting_task: Option<listeners::Starting>,
    layouts: Vec<Option<layout::Params>>,
    adapters: Vec<Option<list::Adapter>>,
    watching: bool,
    gesture: bool,
    configuration: Option<bool>,
    phase: Option<(crate::dex::Phase, bool)>,
    // A replacement window is built from a bundle, without a user gesture.
    recreating: Option<saved::Step>,
    sensor: Option<sensors::Event>,
    vectors: u32,
    typed: Vec<Option<i32>>,
    filters: power::Filters,
    files: files::Handles,
    download: download::Draft,
    install: installer::Draft,
    notices: notifications::Drafts,
    editors: Vec<preferences::Editor>,
    preference_change: Option<(u8, Value)>,
    intents: Vec<Option<intents::Draft>>,
    bundles: Vec<Option<intents::Values>>,
    // A Fragment may alias a scalar Bundle during Activity.onCreate and
    // the queued lifecycle. No handle survives into a later event.
    fragment_arguments: Option<u8>,
    uris: Vec<Arc<str>>,
    java_uris: java_uri::Handles,
    builders: Vec<Option<Vec<u16>>>,
    transfer: Option<drops::Grant>,
    selected: bool,
    spinner_updates: Vec<usize>,
    picture: Option<MediaBitmap>,
    archive: Option<Arc<VisiblePackage>>,
    clips: Vec<Value>,
    messages: Vec<Toast>,
    styles: spans::Styles,
    live: [bool; input::SLOTS],
}
impl Budget {
    fn new(state: &State) -> Result<Self> {
        Ok(Self {
            clocks: state.clocks.mark(&state.fields)?,
            groups: state.groups.mark(&state.fields)?,
            vectors: state.vectors.mark(&state.fields)?,
            regex: state.regex.mark(&state.fields)?,
            graphics: state.graphics.mark(&state.fields, &state.objects)?,
            iteration: Default::default(),
            #[cfg(any(
                test,
                target_os = "uefi",
                all(target_os = "none", target_arch = "aarch64")
            ))]
            executor: None,
            #[cfg(test)]
            reservation: None,
            steps: STEPS,
            text_bytes: 64 * 1024,
            boxed_numbers: Vec::new(),
            arrays: Vec::new(),
            bytes: Vec::new(),
            chars: Vec::new(),
            reusable: None,
            dispatching: false,
            int_arrays: Vec::new(),
            buffers: Vec::new(),
            strings: 0,
            handlers: Vec::new(),
            starting_task: None,
            layouts: Vec::new(),
            adapters: Vec::new(),
            watching: false,
            gesture: false,
            configuration: None,
            phase: None,
            recreating: None,
            sensor: None,
            typed: Vec::new(),
            filters: Default::default(),
            files: Default::default(),
            download: Default::default(),
            install: Default::default(),
            notices: Default::default(),
            editors: Vec::new(),
            preference_change: None,
            intents: Vec::new(),
            bundles: Vec::new(),
            fragment_arguments: None,
            uris: Vec::new(),
            java_uris: Default::default(),
            builders: Vec::new(),
            transfer: None,
            selected: false,
            spinner_updates: Vec::new(),
            picture: None,
            archive: None,
            clips: Vec::new(),
            messages: Vec::new(),
            styles: Default::default(),
            live: state.live_inputs()?,
        })
    }
}

struct Frame {
    // Only AppComponentFactory's checked framework call sets this.
    component: Option<crate::dex::Component>,
    member: Option<instances::Invocation>,
    // Suppress listener re-entry only for the same CompoundButton, as
    // Android does when a callback calls setChecked on its own button.
    broadcasting: Option<usize>,
    method: usize,
    ip: usize,
    regs: [Option<Value>; MAX_REGISTERS],
    result: Option<Value>,
    caught_exception: bool,
}
impl Frame {
    fn new(p: &Program, method: usize, args: &[Value]) -> Result<Self> {
        Self::from_methods(&p.methods, method, args)
    }
    fn from_methods(
        methods: &[Option<crate::dex::Method>],
        method: usize,
        args: &[Value],
    ) -> Result<Self> {
        let m = methods.get(method).and_then(Option::as_ref).ok_or(Bad)?;
        if args.len() != usize::from(m.params)
            || m.registers < m.params
            || usize::from(m.registers) > MAX_REGISTERS
        {
            return Err(Bad);
        }
        let mut regs = [None; MAX_REGISTERS];
        let first = usize::from(m.registers - m.params);
        for (r, &v) in regs[first..].iter_mut().zip(args) {
            *r = Some(v)
        }
        Ok(Self {
            method,
            component: None,
            broadcasting: None,
            ip: 0,
            member: None,
            regs,
            result: None,
            caught_exception: false,
        })
    }
    fn get(&self, r: u8) -> Result<Value> {
        match self.regs[usize::from(r)] {
            None | Some(Value::Low(_) | Value::High(_) | Value::Long(_)) => Err(Bad),
            Some(value) => Ok(value),
        }
    }
    fn put(&mut self, r: u8, v: Value) {
        self.regs[usize::from(r)] = Some(v);
    }
}

impl State {
    fn application_super(
        &mut self,
        p: &Program,
        target: Call,
        method: usize,
        ip: usize,
        params: &[Value],
    ) -> Result<()> {
        let app = p.application.as_ref().ok_or(Bad)?;
        let valid = if target == Call::AppAttach {
            params == [Value::Application, Value::BaseContext]
        } else {
            params == [Value::Application]
        };
        if !valid || !app.terminal(target, method) || ip != app.super_ip(target) {
            return Err(Bad);
        }
        if target == Call::AppAttach {
            if self.application_bound {
                return Err(Bad);
            }
            self.application_bound = true;
        } else if target == Call::AppCreate {
            if !self.application_bound || self.application_creating {
                return Err(Bad);
            }
            if !app.clock_stores.is_empty() {
                self.numbers.begin_clocks(p)?;
            }
            if !app.handler_stores.is_empty() {
                self.numbers.begin_handlers(p)?;
            }
            self.application_creating = true;
        }
        Ok(())
    }

    fn object(&self, i: usize) -> Result<&Object> {
        self.objects.get(i).filter(|v| v.ready).ok_or(Bad)
    }

    fn visible(&self, p: &Program) -> Result<(Vec<View>, String)> {
        if !self.initialized || !self.created {
            return Err(Bad);
        }
        let root = self.display_root()?;
        // Flatten nested vertical LinearLayouts under one scrolling surface.
        // Horizontal rows retain their explicit children and cell order.
        let mut pending = vec![(root, 0usize)];
        let mut seen = [false; NODES];
        let mut order = Vec::new();
        while let Some((index, depth)) = pending.pop() {
            let object = self.object(index)?;
            if depth > 8 || core::mem::replace(seen.get_mut(index).ok_or(Bad)?, true) {
                return Err(Bad);
            }
            if object.kind == Node::Frame && depth == 0 {
                self.frame_order(root, &mut order)?;
            } else if matches!(object.kind, Node::Auto | Node::Spinner) {
                order.push((index, None));
                if object.expanded && object.enabled {
                    for &child in &object.children {
                        let row = self.object(child)?;
                        if !row.filtered {
                            order.push((child, None));
                        }
                    }
                }
            } else if matches!(
                object.kind,
                Node::Column | Node::Scroll | Node::List | Node::Grid | Node::RadioGroup
            ) {
                if object.children.is_empty()
                    || (object.kind == Node::Scroll && (depth != 0 || object.children.len() != 1))
                {
                    return Err(Bad);
                }
                pending.extend(
                    object
                        .children
                        .iter()
                        .rev()
                        .map(|child| (*child, depth + 1)),
                );
            } else {
                order.push((index, None));
            }
        }
        if order.is_empty() {
            return Err(Bad);
        }
        let mut views = Vec::with_capacity(order.len());
        for (index, frame) in order {
            let row = self.object(index)?;
            let children = if row.kind == Node::Row {
                row.children.as_slice()
            } else {
                core::slice::from_ref(&index)
            };
            if children.is_empty() {
                return Err(Bad);
            }
            for &object in children {
                let o = self.object(object)?;
                let kind = match o.kind {
                    Node::Text if o.list_item.is_some() => self.row_kind(object)?,
                    Node::Text => Widget::Text,
                    Node::Spacer => Widget::Spacer,
                    Node::Edit | Node::Auto => Widget::Edit,
                    Node::Web => Widget::WebView,
                    Node::Image => Widget::ImageView,
                    Node::Spinner => Widget::Spinner,
                    Node::Seek => Widget::SeekBar,
                    Node::Progress => Widget::ProgressBar,
                    Node::CheckBox => Widget::CheckBox,
                    Node::Radio => Widget::RadioButton,
                    Node::ToggleButton => Widget::ToggleButton,
                    Node::Switch => Widget::Switch,
                    Node::Button => Widget::Button,
                    _ => return Err(Bad),
                };
                let mut text = o.text.text(p, self)?;
                if o.all_caps {
                    text = text.to_uppercase();
                    if text.len() > 1024 {
                        return Err(Error::Limit);
                    }
                }
                let max_lines = match kind {
                    Widget::Text => 16,
                    Widget::Button => 4,
                    _ => 1,
                };
                if text.split('\n').count() > max_lines {
                    return Err(Bad);
                }
                let input = if kind == Widget::Edit {
                    let hint = o.hint.text(p, self)?;
                    if !input::valid(&text, o.max_units) || !input::valid(&hint, MAX_UNITS) {
                        return Err(Bad);
                    }
                    Some(TextInput {
                        hint,
                        max_units: o.max_units,
                        enabled: o.enabled,
                    })
                } else {
                    None
                };
                let active = if let Some((list, _)) = o.list_item {
                    self.row_enabled(list)?
                } else if o.kind == Node::Spinner {
                    !o.children.is_empty()
                } else {
                    o.kind == Node::Seek || o.kind.checkable() || o.listener.is_some()
                };
                views.push(View {
                    kind,
                    text,
                    input,
                    frame,
                    interactive: frame.is_none_or(|layer| layer.visible) && o.enabled && active,
                    long_press: frame.is_none_or(|layer| layer.visible)
                        && o.enabled
                        && o.long_listener
                        && self.screen.long_click.is_some(),
                    checked: if o.kind == Node::Spinner {
                        o.expanded
                    } else {
                        o.checked
                    },
                    meter: o.kind.meter().then_some((o.meter.value, o.meter.maximum)),
                    ems: o.ems,
                    text_sp: o.size,
                    bold: o.bold,
                    image_height: o.image_height,
                    margin_top: o.margin_top,
                    spacing: o.spacing,
                    color: o.color,
                    centered: o.centered,
                    right_aligned: o.right_aligned,
                    padding: o.padding,
                    weight: o.weight,
                    object,
                    columns: children.len() as u8,
                });
            }
        }
        let web_node = views.iter().find(|v| v.kind == Widget::WebView);
        if let Some(view) = web_node {
            if views.len() != 1
                || self.web.node != Some(view.object)
                || self.web.request.url.is_empty()
            {
                return Err(Error::Framework);
            }
        } else if !self.web.request.url.is_empty() {
            return Err(Error::Framework);
        }
        let title = self.title.unwrap_or(Value::Int(0)).text(p, self)?;
        if title.contains('\n') {
            return Err(Bad);
        }
        Ok((views, title))
    }

    // Both Activity.setContentView(id) and LayoutInflater use the same
    // checked XML nodes. A failed callback lookup drops only new objects.
    fn inflate_tree(&mut self, p: &Program, id: u32) -> Result<usize> {
        let start = self.objects.len();
        let layout = p.resources.layout_for(id, p.viewport)?;
        if layout.is_empty() || layout.len() > NODES.saturating_sub(start) {
            return Err(Error::Budget);
        }
        self.objects
            .try_reserve(layout.len())
            .map_err(|_| Error::Budget)?;
        self.append_tree(p, layout, start)
            .inspect_err(|_| self.objects.truncate(start))?;
        Ok(start)
    }

    fn append_tree(
        &mut self,
        p: &Program,
        layout: &[crate::resources::Item],
        start: usize,
    ) -> Result<()> {
        for (i, item) in layout.iter().enumerate() {
            if item.parent.map_or(i != 0, |parent| parent >= i) {
                return Err(Bad);
            }
            let mut o = Object::new(item.kind);
            o.frame = item.frame.map(|frame| (start, frame));
            o.id = item.id;
            if let Some(name) = item.click.as_deref() {
                o.listener = Some(listeners::Click::Activity(
                    *p.xml_clicks
                        .get(&self.screen.init)
                        .and_then(|m| m.get(name))
                        .ok_or(Error::Resources)?,
                ));
            }
            o.ready = true;
            o.enabled = item.enabled;
            o.checked = item.checked;
            o.text = item.text.map_or(Value::Int(0), Value::Resource);
            o.hint = item.hint.map_or(Value::Int(0), Value::Resource);
            o.max_units = item.max_units;
            o.picker = item.picker;
            o.meter = item.meter;
            o.ems = item.ems;
            o.toggle = item.toggle;
            if let Some(labels) = o.toggle {
                o.text = Value::Resource(labels[usize::from(o.checked)]);
            }
            o.size = item.size;
            o.bold = item.bold;
            o.weight = item.weight;
            o.image_height = item.image_height;
            o.spacing = item.spacing;
            o.color = item.color;
            o.centered = item.centered;
            o.right_aligned = item.right_aligned;
            o.padding = item.padding;
            let next = self.objects.len();
            if let Some(parent) = item.parent {
                self.objects
                    .get_mut(start + parent)
                    .ok_or(Bad)?
                    .children
                    .push(next);
            }
            self.objects.push(o);
        }
        Ok(())
    }

    fn find(&self, id: i32) -> Result<Value> {
        match self.content {
            Some(root) => self.find_from(root, id),
            None => Ok(Value::Int(0)),
        }
    }

    // Preorder including the receiver. Equal IDs in an independent
    // inflation cannot affect the result. The fixed stack needs no heap.
    fn find_from(&self, root: usize, id: i32) -> Result<Value> {
        if id < 0 {
            self.object(root)?;
            return Ok(Value::Int(0));
        }
        let mut pending = [0usize; NODES];
        let mut seen = [false; NODES];
        pending[0] = root;
        let mut len = 1;
        while len != 0 {
            len -= 1;
            let index = pending[len];
            if core::mem::replace(seen.get_mut(index).ok_or(Bad)?, true) {
                return Err(Bad);
            }
            let o = self.object(index)?;
            if o.id == id {
                return Ok(Value::Object(index));
            }
            for &child in o.children.iter().rev() {
                *pending.get_mut(len).ok_or(Bad)? = child;
                len += 1;
            }
        }
        Ok(Value::Int(0))
    }

    fn set_checked(
        &mut self,
        p: &Program,
        target: usize,
        checked: Option<bool>,
    ) -> Result<Option<Frame>> {
        if !self.object(target)?.kind.checkable() {
            return Err(Bad);
        }
        let selected = self.objects[target].checked;
        let radio = self.objects[target].kind == Node::Radio;
        let next = checked.unwrap_or(radio || !selected);
        if selected == next {
            return Ok(None);
        }
        if radio && let Some(group) = self.radio_parent(target) {
            let id = if next { self.objects[target].id } else { -1 };
            return self.check_radio(p, group, id);
        }
        let o = &mut self.objects[target];
        o.checked = next;
        if let Some(labels) = o.toggle {
            o.text = Value::Resource(labels[usize::from(next)]);
        }
        if o.broadcasting || !o.change_listener {
            return Ok(None);
        }
        let mut frame = Frame::new(
            p,
            self.screen.change.ok_or(Bad)?,
            &[
                Value::This,
                Value::Object(target),
                Value::Int(i32::from(next)),
            ],
        )?;
        o.broadcasting = true;
        frame.broadcasting = Some(target);
        Ok(Some(frame))
    }

    fn framework(
        &mut self,
        p: &Program,
        call: Call,
        args: &[Value],
        remaining: &mut usize,
    ) -> Result<Option<Value>> {
        use Call::*;
        let arg = |i: usize| args.get(i).copied().ok_or(Bad);
        let this = arg(0)?;
        match call {
            BaseInit if this == Value::This && !self.initialized => self.initialized = true,
            BaseCreate
                if this == Value::This
                    && self.attached
                    && !self.created
                    && arg(1)? == Value::Int(0) =>
            {
                self.created = true;
            }
            SetVisibility | GetVisibility => return self.frame_visibility(call, args),
            SetTheme => {
                let [Value::This, Value::Int(id)] = args else {
                    return Err(Bad);
                };
                // No post-inflation restyling or inheritance from an already
                // applied style. Only replace a complete supported palette.
                if !self.initialized
                    || !self.attached
                    || self.content.is_some()
                    || self.pending.is_some()
                    || !self.objects.is_empty()
                {
                    return Err(Error::Framework);
                }
                self.theme = Some(p.resources.theme(*id as u32)?);
            }
            RequestWindowFeature => {
                let [Value::This, Value::Int(feature)] = args else {
                    return Err(Bad);
                };
                // The window exists at attach, before super.onCreate. Even an
                // unavailable feature must be requested before installing content.
                if !self.initialized
                    || !self.attached
                    || self.content.is_some()
                    || self.pending.is_some()
                {
                    return Err(Error::Framework);
                }
                match *feature {
                    // Window.FEATURE_NO_TITLE. Keep setTitle's value intact.
                    1 => self.no_title = true,
                    // No Android ActionBar, overlay, transitions or custom decor.
                    0 | 2..=13 => return Ok(Some(Value::Int(0))),
                    _ => return Err(Error::Framework),
                }
                return Ok(Some(Value::Int(1)));
            }
            Inflate if this == Value::This && self.fragments.idle() => {
                self.content = Some(self.inflate_tree(p, arg(1)?.int()? as u32)?);
            }
            GetInflater => {
                if args != [Value::This]
                    || !self.initialized
                    || !self.attached
                    || !self.created
                    || self.pending.is_some()
                {
                    return Err(Bad);
                }
                return Ok(Some(Value::Inflater));
            }
            InflateDetached => {
                let [Value::Inflater, Value::Int(id), parent, Value::Int(0)] = args else {
                    return Err(Error::Framework);
                };
                // The parent supplies context only. No attachment, no
                // transaction and no fallback replacing the live root.
                if !self.created
                    || !self.attached
                    || self.pending.is_some()
                    || !self.fragments.permits_parent(*parent)
                {
                    return Err(Error::Framework);
                }
                match *parent {
                    Value::Int(0) => {}
                    Value::Object(index)
                        if self.content == Some(index)
                            && self.object(index)?.kind == Node::Frame => {}
                    _ => return Err(Error::Framework),
                }
                let root = self.inflate_tree(p, *id as u32)?;
                self.objects[root].detached = true;
                return Ok(Some(Value::Object(root)));
            }
            FindDescendant => {
                let [Value::Object(root), Value::Int(id)] = args else {
                    return Err(Bad);
                };
                return Ok(Some(self.find_from(*root, *id)?));
            }
            FindView if this == Value::This => return Ok(Some(self.find(arg(1)?.int()?)?)),
            TitleResource | GetString
                if this == Value::This || (call == GetString && this == Value::Application) =>
            {
                let text = Value::Resource(p.resources.reference(arg(1)?.int()? as u32)?);
                if call == GetString {
                    return Ok(Some(text));
                }
                self.title = Some(text);
            }
            SetContent if this == Value::This && self.fragments.idle() => {
                let object = arg(1)?.object()?;
                if self
                    .object(object)?
                    .frame
                    .is_some_and(|(root, _)| root != object)
                    || self.objects.iter().any(|v| v.children.contains(&object))
                {
                    return Err(Error::Framework);
                }
                if self.pending.is_some() {
                    return Err(Error::Framework);
                }
                self.objects[object].detached = false;
                self.content = Some(object);
            }
            SetTitle if this == Value::This => {
                let src = arg(1)?;
                self.title = Some(if src == Value::Int(0) {
                    src
                } else {
                    src.snapshot(self)?
                });
            }
            Construct(kind) if matches!(arg(1)?, Value::This | Value::Application) => {
                if self.custom_is(this.object()?) {
                    return Err(Bad);
                }
                let o = self.objects.get_mut(this.object()?).ok_or(Bad)?;
                if o.kind != kind || o.ready {
                    return Err(Bad);
                }
                o.ready = true;
            }
            ToString => return Ok(Some(Value::Number(this.int()?))),
            Snapshot | Length | CharAt | IsEmpty | IsSpace | CodePointCount | ContentEquals => {
                return self.string_call(p, call, args, remaining).map(Some);
            }
            _ => {
                let receiver = this.object()?;
                let kind = self.object(receiver)?.kind;
                // A watcher may update labels. Re-entering or silently replacing
                // another watched field is not an accepted text contract.
                if self.objects[receiver].watcher && matches!(call, SetText | TextResource) {
                    return Err(Error::Framework);
                }
                if call == AddView {
                    let child = arg(1)?.object()?;
                    let child_kind = self.object(child)?.kind;
                    let valid_parent = match kind {
                        Node::Column => !child_kind.container(),
                        Node::Scroll => {
                            self.objects[receiver].children.is_empty()
                                && (child_kind == Node::Column || !child_kind.container())
                        }
                        _ => false,
                    };
                    if !valid_parent
                        || self.objects[receiver].frame.is_some()
                        || self.object(child)?.frame.is_some()
                        || self.objects.iter().any(|o| o.children.contains(&child))
                    {
                        return Err(Bad);
                    }
                    self.objects[receiver].children.push(child);
                    return Ok(None);
                }
                if matches!(call, SetText | SetHint) {
                    let src = arg(1)?;
                    let value = if src == Value::Int(0) {
                        src
                    } else {
                        src.snapshot(self)?
                    };
                    let o = &mut self.objects[receiver];
                    match call {
                        SetText if !kind.container() => o.text = value,
                        SetHint if kind.editable() => o.hint = value,
                        _ => return Err(Bad),
                    }
                    return Ok(None);
                }
                if call == SelectedRadio {
                    return Ok(Some(Value::Int(self.radio_selected(receiver)?)));
                }
                if call == SetCheckedListener
                    && kind == Node::Radio
                    && self.radio_parent(receiver).is_some()
                {
                    // Group callbacks are supported. Per-child callbacks
                    // would require delivering a second ordered event.
                    return Err(Error::Framework);
                }
                let o = &mut self.objects[receiver];
                match call {
                    SetRadioListener if kind == Node::RadioGroup => {
                        o.change_listener = match arg(1)? {
                            Value::This if self.screen.radio.is_some() => true,
                            Value::Int(0) => false,
                            _ => return Err(Bad),
                        }
                    }
                    WatchText
                        if kind.editable()
                            && !o.watcher
                            && arg(1)? == Value::This
                            && self.screen.watcher.is_some() =>
                    {
                        o.watcher = true
                    }
                    OnItem if matches!(kind, Node::List | Node::Grid) => {
                        o.item_listener = match arg(1)? {
                            Value::This if self.screen.item_click.is_some() => true,
                            Value::Int(0) => false,
                            _ => return Err(Bad),
                        };
                    }
                    GetId => return Ok(Some(Value::Int(o.id))),
                    GetText if kind.editable() => return Ok(Some(Value::Editable(receiver))),
                    GetText if !kind.container() => return Ok(Some(o.text.non_null())),
                    GetHint if kind.editable() => return Ok(Some(o.hint)),
                    HintResource if kind.editable() => {
                        o.hint = Value::Resource(p.resources.reference(arg(1)?.int()? as u32)?)
                    }
                    SingleLine if kind.editable() && (args.len() == 1 || arg(1)?.int()? == 1) => {}
                    InputType if kind.editable() && arg(1)?.int()? == 1 => {}
                    SingleLine | InputType => return Err(Error::Framework),
                    TextResource if !kind.container() => {
                        o.text = Value::Resource(p.resources.reference(arg(1)?.int()? as u32)?);
                    }
                    SetOrientation if kind == Node::Column && arg(1)?.int()? == 1 => {}
                    SetDragListener
                        if o.frame.is_none()
                            && matches!(kind, Node::Text | Node::Button | Node::Edit) =>
                    {
                        o.drag_listener = match arg(1)? {
                            Value::This if self.screen.drag.is_some() => true,
                            Value::Int(0) => false,
                            _ => return Err(Bad),
                        }
                    }
                    SetLongListener if matches!(kind, Node::Text | Node::Button) => {
                        o.long_listener = match arg(1)? {
                            Value::This if self.screen.long_click.is_some() => true,
                            Value::Int(0) => false,
                            _ => return Err(Bad),
                        }
                    }
                    SetSeekListener if kind == Node::Seek => {
                        o.change_listener = match arg(1)? {
                            Value::This if self.screen.seek.is_some() => true,
                            Value::Int(0) => false,
                            _ => return Err(Bad),
                        }
                    }
                    Progress if kind.meter() => {
                        return Ok(Some(Value::Int(i32::from(o.meter.value))));
                    }
                    Maximum if kind.meter() => {
                        return Ok(Some(Value::Int(i32::from(o.meter.maximum))));
                    }
                    SetCheckedListener if kind.checkable() => {
                        o.change_listener = match arg(1)? {
                            Value::This if self.screen.change.is_some() => true,
                            Value::Int(0) => false,
                            _ => return Err(Bad),
                        }
                    }
                    Checked if kind.checkable() => {
                        return Ok(Some(Value::Int(i32::from(o.checked))));
                    }
                    SetEnabled if !kind.container() => o.enabled = arg(1)?.int()? != 0,
                    SetPadding
                        if o.frame.is_none() || !matches!(kind, Node::Frame | Node::Scroll) =>
                    {
                        let mut padding = [0; 4];
                        for (i, side) in padding.iter_mut().enumerate() {
                            let px = arg(i + 1)?.int()?;
                            *side = if kind == Node::Column && o.detached {
                                // Android takes physical pixels. The mounted
                                // fragment exposes logical insets to the shell.
                                p.viewport.ok_or(Bad)?.logical_inset(px)?
                            } else {
                                px.clamp(0, 40) as u16
                            };
                        }
                        o.padding = padding;
                    }
                    SetTextColor if matches!(kind, Node::Text | Node::Button) => {
                        o.color = Some(arg(1)?.int()? as u32);
                    }
                    SetAllCaps if matches!(kind, Node::Text | Node::Button) => {
                        o.all_caps = match arg(1)?.int()? {
                            0 => false,
                            1 => true,
                            _ => return Err(Bad),
                        };
                    }
                    SetBackground if matches!(kind, Node::Column | Node::Scroll) => {
                        o.background = Some(arg(1)?.int()? as u32);
                    }
                    SetGravity if kind == Node::Column => {
                        let g = arg(1)?.int()?;
                        if g & !0x0080_0077 != 0
                            || !matches!(g & 7, 0 | 1 | 3 | 5)
                            || !matches!(g & 0x70, 0 | 0x10 | 0x30 | 0x50)
                        {
                            return Err(Bad);
                        }
                        o.gravity = Some((g & 0x77) as u8);
                    }
                    SetGravity if !kind.container() => {
                        let gravity = arg(1)?.int()? & 7;
                        o.centered = gravity == 1;
                        o.right_aligned = gravity == 5;
                    }
                    SetSize if !kind.container() => {
                        let size = f32::from_bits(arg(1)?.int()? as u32);
                        if !size.is_finite() {
                            return Err(Bad);
                        }
                        o.size = Some(kind.label_size(size));
                    }
                    _ => return Err(Bad),
                }
            }
        }
        Ok(None)
    }

    fn event(&mut self, p: &Program, method: usize, args: &[Value]) -> Result<()> {
        let mut budget = Budget::new(self)?;
        self.run(p, Frame::new(p, method, args)?, &mut budget)?;
        if method == self.screen.create
            && let Some(plan) = p.fragment
        {
            self.fragment_events(p, plan, &mut budget)?;
        }
        Ok(())
    }

    fn run(&mut self, p: &Program, first: Frame, budget: &mut Budget) -> Result<Option<Value>> {
        // A nested system callback shares its budget with a suspended
        // stack whose roots are unavailable here. Never recycle across it.
        let nested = core::mem::replace(&mut budget.dispatching, true);
        let result = self.run_stack(p, first, budget, !nested).and_then(|value| {
            if !nested && !budget.spinner_updates.is_empty() {
                self.dispatch_selections(p, budget)?;
            }
            if !nested && self.custom_view.is_some() {
                self.flush_view(p, budget)?;
            }
            Ok(value)
        });
        budget.dispatching = nested;
        result
    }

    fn run_stack(
        &mut self,
        p: &Program,
        first: Frame,
        budget: &mut Budget,
        outermost: bool,
    ) -> Result<Option<Value>> {
        #[cfg(test)]
        if budget.reservation.is_none() {
            budget.reservation = Some(p.image.as_ref().ok_or(Bad)?.test_reserve()?);
        }
        let mut stack = vec![first];
        let mut monitor = collections::Monitor::default();
        while budget.steps > 0 {
            let (frame, callers) = stack.split_last_mut().ok_or(Bad)?;
            let method = p.methods[frame.method].as_ref().ok_or(Bad)?;
            #[cfg(any(target_os = "uefi", all(target_os = "none", target_arch = "aarch64")))]
            {
                let image = p.image.as_ref().ok_or(Bad)?;
                if budget.executor.is_none() {
                    budget.executor = Some(crate::native::begin(image)?);
                }
                frame.service(
                    image,
                    budget.executor.as_deref_mut().ok_or(Bad)?,
                    method.registers,
                    &mut budget.steps,
                )?;
            }
            #[cfg(not(any(target_os = "uefi", all(target_os = "none", target_arch = "aarch64"))))]
            {
                budget.steps -= 1;
            }
            let op = *method.ops.get(frame.ip).ok_or(Bad)?;
            frame.ip += 1;
            budget.prepare_primitive(op, frame, callers, outermost);
            let previous = frame.result.take();
            match op {
                // In a kernel build these instructions have no service
                // points. Reject a bad continuation rather than replay it.
                #[cfg(any(target_os = "uefi", all(target_os = "none", target_arch = "aarch64")))]
                Op::Nop
                | Op::Move(..)
                | Op::Const(..)
                | Op::Unary(..)
                | Op::Long(..)
                | Op::CompareFloat { .. }
                | Op::Goto(..)
                | Op::If { .. }
                | Op::Case { .. }
                | Op::Math { .. }
                | Op::Literal { .. } => return Err(Bad),
                #[cfg(not(any(
                    target_os = "uefi",
                    all(target_os = "none", target_arch = "aarch64")
                )))]
                Op::Nop => {}
                Op::Monitor { enter, register } => monitor.transition(
                    enter,
                    frame.method,
                    frame.get(register)?,
                    &self.groups,
                    budget,
                )?,
                Op::DiscardException(reg) => {
                    if !core::mem::take(&mut frame.caught_exception) {
                        return Err(Bad);
                    }
                    // No exception object can be retained or inspected.
                    // Only the verified decimal fallback may resume after discarding it.
                    frame.regs[usize::from(reg)] = None;
                    if let Some(Op::Return(Some(result))) = method.ops.get(frame.ip)
                        && frame.get(*result)?.int()? != 0
                    {
                        return Err(Bad);
                    }
                }
                #[cfg(not(any(
                    target_os = "uefi",
                    all(target_os = "none", target_arch = "aarch64")
                )))]
                Op::Move(a, b) => frame.put(a, frame.get(b)?),
                Op::Result(a) => {
                    let value = previous.ok_or(Bad)?;
                    if matches!(value, Value::Long(_) | Value::Low(_) | Value::High(_)) {
                        return Err(Bad);
                    }
                    frame.put(a, value);
                }
                Op::WideResult(a) => {
                    let Some(Value::Long(value)) = previous else {
                        return Err(Bad);
                    };
                    frame.put_long(a, value)?;
                }
                #[cfg(not(any(
                    target_os = "uefi",
                    all(target_os = "none", target_arch = "aarch64")
                )))]
                Op::Long(op) => frame.compute_long(op)?,
                #[cfg(not(any(
                    target_os = "uefi",
                    all(target_os = "none", target_arch = "aarch64")
                )))]
                Op::Const(a, n) => frame.put(a, Value::Int(n)),
                Op::Label(a, s) => frame.put(a, Value::String(s)),
                Op::Device(a, property) => frame.put(a, Value::Platform(property.read(p.device))),
                Op::Platform(a, s) => frame.put(a, Value::Platform(s)),
                Op::CategoryCast(r) => self.category_cast(p, frame.method, frame.get(r)?)?,
                Op::PackageCast(r) => {
                    if !matches!(frame.get(r)?, Value::Int(0) | Value::PackageInfo(_)) {
                        return Err(Bad);
                    }
                }
                Op::SensorRead { dst, actor, member } => {
                    budget.sensor.ok_or(Bad)?.read(frame, dst, actor, member)?;
                }
                Op::DisplayRead { dst, actor, member } => {
                    let actor = frame.get(actor)?;
                    let value = match member {
                        Attribute::ResourceId => budget.typed_resource(actor)?,
                        _ => p.viewport.ok_or(Bad)?.read(actor, member)?,
                    };
                    frame.put(dst, value);
                }
                Op::PackageRead { dst, actor, member } => {
                    let value = self.package_field(p, frame.get(actor)?, member, budget)?;
                    frame.put(dst, value);
                }
                Op::BitmapCast(r) => {
                    if !matches!(
                        frame.get(r)?,
                        Value::Int(0) | Value::CameraBitmap | Value::MediaBitmap
                            | Value::Graphic(crate::dex::Graphic::Bitmap, _)
                    ) {
                        return Err(Bad);
                    }
                }
                Op::ArrayLength(dst, array) => {
                    let len = match frame.get(array)? {
                        Value::PermissionNames | Value::NoticeNames | Value::GrantResults(_) => 1,
                        Value::SensorValues => budget.sensor.ok_or(Bad)?.len(),
                        Value::Floats(i) => self.vectors.get(i)?.len(),
                        Value::Doubles(id) => p.doubles.get(usize::from(id)).ok_or(Bad)?.len(),
                        Value::Bytes(i) => budget.bytes(i)?.len(),
                        Value::Chars(i) => budget.chars(i)?.len(),
                        Value::IntArray(i) => budget.int_array(i)?.len(),
                        Value::Ints(i) => self.ints(frame, i)?.len(),
                        Value::Directory(i) => {
                            self.preferences.check_private()?;
                            budget.arrays.get(usize::from(i)).ok_or(Bad)?.len()
                        }
                        Value::Array(i) | Value::ResourceArray(i) | Value::StringArray(i) => {
                            budget.arrays.get(usize::from(i)).ok_or(Bad)?.len()
                        }
                        a => p.words(a)?.len(),
                    };
                    frame.put(dst, Value::Int(len as i32));
                }
                Op::GetInt(dst, array, index) => {
                    let value = match (frame.get(array)?, frame.get(index)?) {
                        (Value::SensorValues, Value::Int(i)) => budget.sensor.ok_or(Bad)?.bits(i)?,
                        (Value::Floats(slot), Value::Int(i)) => self.vectors.get(slot)?
                            .get(usize::try_from(i).map_err(|_| Bad)?)
                            .ok_or(Bad)?.to_bits() as i32,
                        (Value::GrantResults(granted), Value::Int(0)) => {
                            if granted {
                                0
                            } else {
                                -1
                            }
                        }
                        (Value::IntArray(slot), Value::Int(i)) => *budget
                            .int_array(slot)?
                            .get(usize::try_from(i).map_err(|_| Bad)?)
                            .ok_or(Bad)?,
                        (Value::Ints(slot), Value::Int(i)) => *self
                            .ints(frame, slot)?
                            .get(usize::try_from(i).map_err(|_| Bad)?)
                            .ok_or(Bad)?,
                        _ => return Err(Bad),
                    };
                    frame.put(dst, Value::Int(value));
                }
                Op::DownloadClass(dst) => frame.put(dst, Value::DownloadClass),
                Op::DownloadCast(r) => {
                    if !matches!(frame.get(r)?, Value::Int(0) | Value::DownloadManager) {
                        return Err(Bad);
                    }
                }
                Op::NewSessionParams(dst) => frame.put(dst, budget.install.allocate()?),
                Op::OpenWrite(first) => {
                    frame.result = Some(self.session_write(p, budget, frame, first)?);
                }
                Op::NewDownload(dst) => frame.put(dst, budget.download.allocate()?),
                Op::NotificationClass(dst) => frame.put(dst, Value::NotificationClass),
                Op::NotificationCast(r) => {
                    if !matches!(frame.get(r)?, Value::Int(0) | Value::NotificationManager) {
                        return Err(Bad);
                    }
                }
                Op::NewJavaUri(dst) => frame.put(dst, budget.java_uris.allocate()?),
                Op::NewCustomView(dst) => frame.put(dst, self.new_custom(p)?),
                Op::CustomCast(reg) => self.check_custom(frame.get(reg)?)?,
                Op::LayoutTopMargin { reg, actor, write } => {
                    let value = if write { Some(frame.get(reg)?) } else { None };
                    let margin = budget.layout_margin(frame.get(actor)?, value)?;
                    if !write {
                        frame.put(reg, margin);
                    }
                }
                Op::NewGraphic(dst, kind) => {
                    frame.put(dst, self.graphics.reserve(kind, &mut budget.graphics)?);
                }
                Op::GraphicCast(reg, kind) => {
                    if !frame.get(reg)?.matches(Field::Graphic(kind)) {
                        return Err(Bad);
                    }
                }
                Op::DrawingConstant(dst, k) => frame.put(dst, Value::DrawingConstant(k)),
                Op::GraphicAccess { reg, actor, member, write } => {
                    let value = if write { Some(frame.get(reg)?) } else { None };
                    let result = self.graphics.member(
                        frame.get(actor)?, member, value, &mut budget.graphics,
                    )?;
                    if !write {
                        frame.put(reg, result);
                    }
                }
                Op::DrawRange(first, op) => {
                    let words = usize::from(op.range().ok_or(Bad)?);
                    let mut values = [Value::Int(0); 8];
                    let args = values.get_mut(..words).ok_or(Bad)?;
                    for (i, v) in args.iter_mut().enumerate() {
                        *v = frame.get(first.checked_add(i as u8).ok_or(Bad)?)?;
                    }
                    self.drawing_call(p, op, args, budget)?;
                }
                Op::NewChannel(dst) => frame.put(dst, budget.notices.channel()?),
                Op::NewNotificationBuilder(dst) => frame.put(dst, budget.notices.builder()?),
                Op::NewPrivate(dst, kind) => frame.put(dst, budget.files.allocate(kind)?),
                Op::ConnectivityClass(dst) => frame.put(dst, Value::ConnectivityClass),
                Op::ConnectivityCast(r) => {
                    if !matches!(frame.get(r)?, Value::Int(0) | Value::ConnectivityManager) {
                        return Err(Bad);
                    }
                }
                Op::BatteryClass(dst) => frame.put(dst, Value::BatteryClass),
                Op::SensorClass(dst) => frame.put(dst, Value::SensorClass),
                Op::NewFloats(dst, n) => {
                    frame.put(dst, self.vectors.allocate(frame.get(n)?, budget)?);
                }
                Op::FloatArrayCast(r) => match frame.get(r)? {
                    Value::Int(0) => {}
                    Value::SensorValues if budget.sensor.is_some() => {}
                    Value::Floats(id) => { self.vectors.get(id)?; }
                    _ => return Err(Bad),
                },
                Op::SensorCast(r) => {
                    if !matches!(frame.get(r)?, Value::Int(0) | Value::SensorManager) {
                        return Err(Bad);
                    }
                }
                Op::HapticClass(dst, k) => frame.put(dst, Value::HapticClass(k)),
                Op::HapticCast(r, k) => {
                    let v = frame.get(r)?;
                    if v != Value::Int(0) && v != Value::Haptic(k) {
                        return Err(Bad);
                    }
                }
                Op::BatteryCast(r) => {
                    if !matches!(frame.get(r)?, Value::Int(0) | Value::BatteryManager) {
                        return Err(Bad);
                    }
                }
                Op::NewFilter(dst) => frame.put(dst, budget.filters.new_filter()?),
                Op::ClipboardCast(r) => {
                    if !matches!(frame.get(r)?, Value::Int(0) | Value::Clipboard) {
                        return Err(Bad);
                    }
                }
                Op::LoaderTest { dst, object, class } => {
                    frame.put(dst, java::loader_test(class, frame.get(object)?)?);
                }
                Op::Class(dst, id) => frame.put(dst, Value::Class(id)),
                Op::NewTime(dst, kind) => {
                    frame.put(dst, self.clocks.reserve(kind, budget)?);
                }
                Op::NewTyped(dst) => frame.put(dst, budget.new_typed()?),
                Op::NewBuilder(dst) => frame.put(dst, budget.new_builder()?),
                Op::ProviderAuthority { dst, actor } => {
                    if self.provider != Some(factory::ProviderPhase::Checking)
                        || p.provider.as_ref().and_then(|plan| plan.attach) != Some(frame.method)
                        || frame.get(actor)? != Value::ProviderInfo
                    {
                        return Err(Bad);
                    }
                    frame.put(dst, Value::ProviderAuthority);
                }
                Op::NewFailure(dst, kind) if self.checking_provider() && frame.ip == 1 => {
                    frame.put(dst, Value::Failure(kind, None));
                }
                Op::ThrowFailure(src) if self.checking_provider() && frame.ip == 3 => {
                    let Value::Failure(_, Some(message)) = frame.get(src)? else {
                        return Err(Bad);
                    };
                    p.strings.get(usize::from(message)).ok_or(Bad)?;
                    // No catch or finally handler exists on this verified
                    // path. An escaping exception aborts the cold start.
                    return Err(Error::Framework);
                }
                Op::ThrowFailure(_) | Op::NewFailure(..) => return Err(Bad),
                Op::ProviderField {
                    register,
                    field,
                    store,
                } => {
                    self.provider_field(p, frame, usize::from(field), register, store)?;
                }
                Op::RecordInit {
                    first,
                    class,
                    method,
                } => {
                    if stack.len() >= FRAMES {
                        return Err(Error::Budget);
                    }
                    let next =
                        self.record_frame(p, stack.last().ok_or(Bad)?, first, class, method)?;
                    stack.push(next);
                }
                Op::NewInstance(dst, class) => {
                    if !self.initializing_provider(p, frame.method)
                        && (!self.initialized
                            || frame.method != self.screen.init && frame.method != self.screen.create)
                    {
                        return Err(Bad);
                    }
                    frame.put(dst, self.allocate_instance(class)?);
                }
                Op::NewFragment(dst) => {
                    if budget.selected || budget.transfer.is_some() || p.fragment.is_none() {
                        return Err(Error::Framework);
                    }
                    frame.put(dst, self.allocate_fragment(frame.method)?);
                }
                Op::NewListener(dst, init) => frame.put(dst, budget.listener_slot(init, None)?),
                Op::StaticTask { .. } => {
                    if let Some(next) = self.static_task(p, frame, budget)? {
                        if stack.len() >= FRAMES {
                            return Err(Error::Budget);
                        }
                        stack.push(next);
                    }
                }
                Op::NewHandler(dst) => frame.put(dst, self.main_queue.allocate()?),
                Op::ReadListener {
                    dst,
                    actor,
                    field,
                    init,
                } => frame.put(dst, budget.captured(frame.get(actor)?, init, field)?),
                Op::NewClient(dst) => frame.put(dst, self.web_client()?),
                Op::NewIntent(dst) => frame.put(dst, budget.allocate_intent()?),
                Op::NewStyled(dst) => frame.put(dst, budget.styles.new_string()?),
                Op::NewColorSpan(dst) => frame.put(dst, budget.styles.new_color()?),
                Op::NewBundle(dst) => frame.put(dst, budget.allocate_bundle(None)?),
                Op::NewLayout(dst) => frame.put(dst, budget.allocate_layout()?),
                Op::NewAdapter(dst) => frame.put(dst, budget.allocate_adapter()?),
                Op::StaticArray(dst, key) => frame.put(dst, Value::Strings(key)),
                Op::StaticDoubles(dst, key) => frame.put(dst, Value::Doubles(key)),
                Op::GetDouble(dst, array, index) => {
                    let Value::Doubles(id) = frame.get(array)? else {
                        return Err(Bad);
                    };
                    let i = usize::try_from(frame.get(index)?.int()?).map_err(|_| Bad)?;
                    let n = p.doubles.get(usize::from(id)).and_then(|a| a.get(i)).ok_or(Bad)?;
                    frame.put_long(dst, *n)?;
                }
                Op::Constant { store, field, register } => {
                    use crate::dex::{Constant, GroupKind};
                    let index = usize::from(field);
                    let current = *self.fields.get(index).ok_or(Bad)?;
                    let value = if store {
                        if current != Value::Int(0) { return Err(Bad); }
                        frame.get(register)?
                    } else { current };
                    match (p.fields.get(index), value) {
                        (Some(Field::Constant(Constant::Pattern)), Value::Pattern(id)) =>
                            self.regex.ready(id)?,
                        (Some(Field::Constant(Constant::Set)), Value::Group(GroupKind::HashSet, id)) =>
                            self.groups.ready(GroupKind::HashSet, id)?,
                        _ => return Err(Bad),
                    }
                    if store { self.fields[index] = value; } else { frame.put(register, value); }
                }
                Op::SettingsField { .. } => {
                    if let Some(first) = self.numbers.settings_field(p, frame)? {
                        if stack.len() >= FRAMES {
                            return Err(Error::Budget);
                        }
                        stack.push(first);
                    }
                }
                Op::SettingsContext { register, field } => {
                    self.numbers
                        .settings_context(p, frame, &self.contexts, field, register)?;
                }
                Op::ApplicationNumber {
                    store,
                    register,
                    field,
                } => {
                    self.numbers.access(p, frame, field, register, store)?;
                }
                Op::StaticHandler {
                    field,
                    register,
                    store,
                } => {
                    self.numbers
                        .handler(p, frame, field, register, store, &self.main_queue)?;
                }
                Op::StaticContext {
                    store,
                    register,
                    field,
                } => {
                    self.static_context(p, frame, field, register, store)?;
                }
                Op::GetObject(dst, array, index) => {
                    let value = match (frame.get(array)?, frame.get(index)?) {
                        (Value::NoticeNames, Value::Int(0)) => Value::Platform(notifications::PERMISSION),
                        (Value::PermissionNames, Value::Int(0)) => {
                            Value::Platform(camera::PERMISSION)
                        }
                        (Value::Directory(slot), index) => {
                            self.preferences.check_private()?;
                            budget.directory_at(slot, index)?
                        }
                        (Value::Array(slot) | Value::ResourceArray(slot) | Value::StringArray(slot), index) => {
                            budget.resource_item(slot, index)?
                        }
                        (a, i) => p.word(a, i)?,
                    };
                    frame.put(dst, value);
                }
                Op::Utf8(dst) => frame.put(dst, Value::Utf8),
                Op::RootLocale(dst) => frame.put(dst, Value::RootLocale),
                Op::UsLocale(dst) => frame.put(dst, Value::UsLocale),
                Op::Decimal(op) => frame.decimal_op(op)?,
                Op::NewString(dst) => frame.put(dst, budget.new_string()?),
                Op::NewBuffer(dst) => frame.put(dst, budget.new_buffer()?),
                Op::NewGroup(dst, kind) => frame.put(dst, self.groups.allocate(kind, budget)?),
                Op::StringArrayCast(reg) => {
                    if !matches!(
                        frame.get(reg)?,
                        Value::Int(0) | Value::StringArray(_) | Value::ResourceArray(_) | Value::Strings(_)
                    ) {
                        return Err(Bad);
                    }
                }
                Op::GroupCast(reg, kind) => {
                    if !frame.get(reg)?.matches(Field::Group(kind)) {
                        return Err(Bad);
                    }
                }
                Op::MapEntryCast(reg) => {
                    if !matches!(frame.get(reg)?, Value::Int(0) | Value::MapEntry(..)) {
                        return Err(Bad);
                    }
                }
                Op::IntegerCast(reg) => {
                    if !matches!(frame.get(reg)?, Value::Int(0) | Value::Integer(_)) {
                        return Err(Bad);
                    }
                }
                #[cfg(any(test, feature = "stream-launch"))]
                Op::Startup(_) => return Err(Bad),
                Op::ComponentCast(reg, kind) => {
                    self.check_component(p, frame, kind, frame.get(reg)?)?;
                }
                Op::StringCast(reg) => {
                    if !frame.get(reg)?.matches(Field::String) {
                        return Err(Bad);
                    }
                }
                Op::NewChars(dst, count) => frame.put(dst, budget.new_chars(frame.get(count)?)?),
                Op::GetChar(dst, array, index) => {
                    frame.put(dst, budget.get_char(frame.get(array)?, frame.get(index)?)?);
                }
                Op::PutChar(value, array, index) => {
                    budget.put_char(frame.get(array)?, frame.get(index)?, frame.get(value)?)?;
                }
                Op::NewBytes(dst, count) => frame.put(dst, budget.new_bytes(frame.get(count)?)?),
                Op::GetByte(dst, array, index) => {
                    frame.put(dst, budget.get_byte(frame.get(array)?, frame.get(index)?)?);
                }
                Op::PutByte(value, array, index) => {
                    budget.put_byte(frame.get(array)?, frame.get(index)?, frame.get(value)?)?;
                }
                Op::NewIntArray(dst, count) => {
                    frame.put(dst, budget.new_int_array(frame.get(count)?)?);
                }
                Op::PutArrayInt(value, array, index) => {
                    let (array, i, v) = (frame.get(array)?, frame.get(index)?, frame.get(value)?);
                    if let Value::Floats(id) = array {
                        self.vectors.put(id, i, v)?;
                    } else {
                        budget.put_array_int(array, i, v)?;
                    }
                }
                Op::NewInts(dst, count) => {
                    let handle = self.new_ints(frame, frame.get(count)?.int()?, &[])?;
                    frame.put(dst, handle);
                }
                Op::PutInt(value, array, index) => self.put_int(
                    frame,
                    frame.get(array)?,
                    frame.get(index)?.int()?,
                    frame.get(value)?.int()?,
                )?,
                Op::NewStringArray(dst, count) => {
                    frame.put(dst, budget.new_string_array(frame.get(count)?.int()?)?);
                }
                Op::NewProjection(dst, count) => {
                    frame.put(dst, budget.projection(frame.get(count)?.int()?)?);
                }
                Op::Query(first) => {
                    frame.result = Some(self.query_document(p, budget, frame, first)?);
                }
                Op::NewArray(dst, count) => {
                    let n = frame.get(count)?.int()?;
                    frame.put(dst, budget.array(n)?);
                }
                Op::PutObject(value, array, index) => {
                    budget.store(
                        frame.get(array)?,
                        frame.get(index)?.int()?,
                        frame.get(value)?,
                    )?;
                }
                #[cfg(not(any(
                    target_os = "uefi",
                    all(target_os = "none", target_arch = "aarch64")
                )))]
                Op::Unary(operation, dst, src) => {
                    let value = unary(operation, frame.get(src)?.int()?);
                    frame.put(dst, Value::Int(value));
                }
                Op::Cast(r, ty) => {
                    let value = frame.get(r)?;
                    if value != Value::Int(0) {
                        let id = value.object()?;
                        let kind = self.object(id)?.kind;
                        if self.custom_is(id) && ty.is_some() {
                            // Image is the native presentation slot. It does
                            // not make an APK-defined View an ImageView.
                            return Err(Bad);
                        }
                        if !match ty {
                            None => true,
                            Some(Node::Text) => {
                                !kind.container() && !kind.meter() && kind != Node::Spinner
                            }
                            Some(Node::Progress) => kind.meter(),
                            Some(Node::Edit) => kind.editable(),
                            Some(Node::Button) => kind == Node::Button || kind.checkable(),
                            Some(Node::Compound) => kind.checkable(),
                            Some(Node::Column) => {
                                matches!(kind, Node::Column | Node::Row | Node::RadioGroup)
                            }
                            Some(other) => other == kind,
                        } {
                            return Err(Bad);
                        }
                    }
                }
                Op::New(a, kind) => {
                    if self.objects.len() >= NODES {
                        return Err(Error::Budget);
                    }
                    frame.put(a, Value::Object(self.objects.len()));
                    self.objects.push(Object::new(kind));
                }
                Op::Field {
                    store,
                    register,
                    actor,
                    field,
                } => {
                    let index = usize::from(field);
                    let kind = *p.fields.get(index).ok_or(Bad)?;
                    if kind == Field::WindowBrightness {
                        self.brightness_field(frame, actor, register, store)?;
                        continue;
                    }
                    if matches!(kind, Field::Fragment(_)) {
                        self.fragment_field(p, frame, index, (actor, register), store)?;
                        continue;
                    }
                    if matches!(
                        kind,
                        Field::MemberInt(..)
                            | Field::MutableInt(..)
                            | Field::CreatedInstance(_)
                            | Field::MemberLong(..)
                            | Field::MemberInts(..)
                            | Field::Instance(_)
                    ) {
                        self.instance_field(frame, kind, index, (actor, register), store)?;
                        continue;
                    }
                    let expected = if p.custom_view.as_ref().is_some_and(|v| v.owns(field)) {
                        Value::Object(self.custom_view.ok_or(Bad)?.object())
                    } else if p.fields[index] == Field::ClientOwner {
                        Value::WebClient
                    } else {
                        Value::This
                    };
                    if frame.get(actor)? != expected {
                        return Err(Bad);
                    }
                    if kind == Field::Runnable {
                        if store {
                            self.save_task(p, budget, field, frame.get(register)?)?;
                        } else {
                            frame.put(register, self.load_task(p, budget, field)?);
                        }
                        continue;
                    }
                    if kind == Field::Wide {
                        if store {
                            self.fields[index] = Value::Long(frame.long(register)?);
                        } else {
                            let bits = match self.fields[index] {
                                Value::Long(bits) => bits,
                                Value::Int(0) => 0, // JVM default for unassigned fields
                                _ => return Err(Bad),
                            };
                            frame.put_long(register, bits)?;
                        }
                        continue;
                    }
                    if store {
                        let value = frame.get(register)?;
                        if kind == Field::CustomView {
                            self.check_custom(value)?;
                        }
                        if !value.matches(p.fields[index]) {
                            return Err(Bad);
                        }
                        if let Value::Time(kind, _) = value {
                            self.clocks.read(value, kind)?;
                        }
                        if let Value::Floats(id) = value {
                            self.vectors.get(id)?;
                        }
                        if let Value::Graphic(kind, slot) = value {
                            self.graphics.ready(kind, slot)?;
                        }
                        if let Value::Group(kind, id) = value {
                            // An uninitialized receiver must not become a root
                            // for a later event or another Activity.
                            self.groups.ready(kind, id)?;
                        }
                        self.fields[index] = value;
                    } else {
                        frame.put(register, self.fields[index])
                    }
                }
                #[cfg(not(any(
                    target_os = "uefi",
                    all(target_os = "none", target_arch = "aarch64")
                )))]
                Op::Goto(to) => frame.ip = usize::from(to),
                #[cfg(not(any(
                    target_os = "uefi",
                    all(target_os = "none", target_arch = "aarch64")
                )))]
                Op::Case {
                    register,
                    key,
                    target,
                } => {
                    if frame.get(register)?.int()? == key {
                        frame.ip = usize::from(target);
                    }
                }
                #[cfg(not(any(
                    target_os = "uefi",
                    all(target_os = "none", target_arch = "aarch64")
                )))]
                Op::If {
                    condition,
                    left,
                    right,
                    target,
                } => {
                    let x = frame.get(left)?;
                    let y = right
                        .map(|r| frame.get(r))
                        .transpose()?
                        .unwrap_or(Value::Int(0));
                    let jump = match condition {
                        0 => x == y,
                        1 => x != y,
                        2 => x.int()? < y.int()?,
                        3 => x.int()? >= y.int()?,
                        4 => x.int()? > y.int()?,
                        5 => x.int()? <= y.int()?,
                        _ => return Err(Bad),
                    };
                    if jump {
                        frame.ip = usize::from(target)
                    }
                }
                #[cfg(not(any(
                    target_os = "uefi",
                    all(target_os = "none", target_arch = "aarch64")
                )))]
                Op::CompareFloat {
                    dst,
                    left,
                    right,
                    nan_greater,
                } => {
                    let x = frame.get(left)?.int()?;
                    let y = frame.get(right)?.int()?;
                    frame.put(dst, Value::Int(compare_float(x, y, nan_greater)));
                }
                #[cfg(not(any(
                    target_os = "uefi",
                    all(target_os = "none", target_arch = "aarch64")
                )))]
                Op::Math {
                    operation,
                    dst,
                    left,
                    right,
                } => {
                    let value =
                        arithmetic(operation, frame.get(left)?.int()?, frame.get(right)?.int()?)?;
                    frame.put(dst, Value::Int(value));
                }
                #[cfg(not(any(
                    target_os = "uefi",
                    all(target_os = "none", target_arch = "aarch64")
                )))]
                Op::Literal {
                    operation,
                    dst,
                    left,
                    right,
                } => {
                    let x = frame.get(left)?.int()?;
                    // rsub-int literals reverse their operands.
                    let value = if operation == 1 {
                        right.wrapping_sub(x)
                    } else {
                        arithmetic(operation, x, right)?
                    };
                    frame.put(dst, Value::Int(value));
                }
                Op::Invoke { target, argc, args } => {
                    let mut values = [Value::Int(0); 5];
                    let params = &mut values[..usize::from(argc)];
                    let pairs = match target {
                        Call::Local(id) => {
                            p.methods.get(id).and_then(Option::as_ref).ok_or(Bad)?.pairs
                        }
                        Call::Civil(op) => op.pairs(),
                        Call::LongString => 1,
                        Call::Haptic(op) => op.pairs(),
                        Call::Decimal(op) => op.pairs(),
                        Call::Looper(op) => op.pairs(),
                        Call::Strings(crate::dex::StringOp::AppendLong) => 0b10,
                        _ => 0,
                    };
                    frame.arguments(params, &args, pairs)?;
                    if params.iter().any(|v| matches!(v, Value::Ints(_)))
                        || (!matches!(target, Call::Instance(..) | Call::ObjectInit)
                            && params.iter().any(|v| matches!(v, Value::Instance(_))))
                    {
                        return Err(Bad);
                    }
                    // Resolve shared InputStream and Uri methods by the actual
                    // receiver before applying the callback restrictions below.
                    // A parsed "content:" string cannot become a picker grant.
                    let target = match (target, params.first()) {
                        // D8 uses the same one-element String[] instruction for
                        // permission names and document projections. A document
                        // callback never becomes a permission request.
                        (Call::Camera(crate::dex::CameraOp::Names), _)
                            if budget.selected && budget.archive.is_none() =>
                        {
                            Call::Drop(crate::dex::DropOp::Projection)
                        }
                        (Call::Drop(kind), Some(Value::Private(_))) => {
                            Call::File(crate::dex::FileOp::input(kind).ok_or(Bad)?)
                        }
                        (Call::File(kind), Some(Value::Transfer(drops::Ref::Stream(id)))) => {
                            Call::Drop(budget.transfer.as_ref().ok_or(Bad)?.asset_op(*id, kind)?)
                        }
                        (
                            Call::Navigate(op),
                            Some(Value::ArchiveUri | Value::Transfer(drops::Ref::Uri)),
                        ) => crate::dex::DropOp::granted_uri(op).map_or(target, Call::Drop),
                        _ => target,
                    };
                    if matches!(target, Call::Snapshot | Call::Length | Call::CharAt)
                        && let Some(Value::Styled(index)) = params.first().copied()
                    {
                        params[0] = budget.styles.plain(index)?;
                    }
                    budget.check_phase(target)?;
                    if budget.watching
                        && matches!(
                            target,
                            Call::Preferences(_)
                                | Call::File(_)
                                | Call::Web(_)
                                | Call::Download(_)
                                | Call::Install(_)
                                | Call::Camera(_)
                                | Call::Catalog(_)
                                | Call::Navigate(_)
                                | Call::SetAdapter
                                | Call::BindAdapter(_)
                                | Call::Inflate
                                | Call::InflateDetached
                                | Call::Fragment(_)
                                | Call::SetContent
                                | Call::RequestWindowFeature
                                | Call::SetTheme
                                | Call::SetVisibility
                                | Call::AddView
                                | Call::CopyText
                                | Call::GetClip
                                | Call::NewClip
                                | Call::SetClip
                                | Call::MakeToast
                                | Call::MakeTextToast
                                | Call::ShowToast
                        )
                    {
                        return Err(Error::Framework);
                    }
                    // An external drop never triggers navigation, storage,
                    // clipboard writes or implicit delegation to another listener.
                    if budget.transfer.is_some()
                        && !budget.selected_bitmap_call(target, params)
                        && !budget.selected_archive_call(target)
                        && !matches!(target, Call::File(op) if budget.install.for_output(op, params))
                        // HostActivity is checked again against the mounted
                        // page and exact result method inside fragment_call.
                        && !(budget.selected
                            && matches!(
                                (target, &*params),
                                (Call::Fragment(crate::dex::FragmentOp::HostActivity), [Value::Fragment])
                            )
                            && p.fragment.is_some_and(|f| f.result == Some(frame.method)))
                        && !matches!(
                            (target, &*params),
                            (
                                Call::Navigate(
                                    crate::dex::Navigation::ReadData
                                        | crate::dex::Navigation::ReadType
                                ),
                                [Value::Selection]
                            )
                        )
                        && matches!(
                            target,
                            Call::Preferences(_)
                                | Call::File(_)
                                | Call::Web(_)
                                | Call::Download(_)
                                | Call::Camera(_)
                                | Call::Catalog(_)
                                | Call::Navigate(_)
                                | Call::SetDragListener
                                | Call::CopyText
                                | Call::GetClip
                                | Call::SetClip
                                | Call::NewClip
                                | Call::Inflate
                                | Call::InflateDetached
                                | Call::Fragment(_)
                                | Call::SetContent
                                | Call::RequestWindowFeature
                                | Call::SetTheme
                                | Call::SetVisibility
                                | Call::AddView
                        )
                    {
                        return Err(Error::Framework);
                    }
                    if target == Call::AddView && params.len() == 3 {
                        self.layout_call(Call::SetLayout, &params[1..], budget, p.viewport)?;
                    }
                    let next = match target {
                        Call::Local(method)
                            if p.fragment
                                .is_some_and(|page| page.document_name == Some(method)) =>
                        {
                            Some(self.document_name_frame(
                                p,
                                frame.method,
                                method,
                                params,
                                budget,
                            )?)
                        }
                        Call::Local(method) => {
                            if let Some(&masks) = p.array_inputs.get(&method) {
                                budget.array_arguments(masks, params)?;
                            }
                            Some(Frame::new(p, method, params)?)
                        }
                        Call::Instance(class, slot, result) => {
                            let mut next = self.instance_frame(p, class, slot, result, params)?;
                            if let Some(caller) = &frame.member {
                                next.member.as_mut().ok_or(Bad)?.delegate(caller)?;
                            }
                            Some(next)
                        }
                        Call::ObjectInit if frame.member.is_some() => {
                            self.instance_parent(frame, params)?;
                            None
                        }
                        Call::LongString => {
                            let text = wide::value(params)?.to_string();
                            budget.charge(text.len())?;
                            frame.result = Some(self.keep_text(&text, &mut budget.live)?);
                            None
                        }
                        Call::FactoryInit | Call::FactorySuper(_) | Call::FactoryHelper(_) => {
                            self.factory_call(p, frame, target, params)?
                        }
                        Call::FailureInit(kind) => {
                            let [Value::Failure(actual, None), Value::String(message)] = params
                            else {
                                return Err(Bad);
                            };
                            if *actual != kind || !self.checking_provider() || frame.ip != 2 {
                                return Err(Bad);
                            }
                            p.strings.get(usize::from(*message)).ok_or(Bad)?;
                            frame.put(args[0], Value::Failure(kind, Some(*message)));
                            None
                        }
                        Call::ProviderAttach => {
                            Some(self.attach_provider(p, frame.method, params)?)
                        }
                        Call::ProviderInit | Call::ProviderContext => {
                            self.provider_call(p, frame, target, params)?;
                            None
                        }
                        Call::AppInit | Call::AppAttach | Call::AppCreate => {
                            self.application_super(p, target, frame.method, frame.ip, params)?;
                            None
                        }
                        Call::Fragment(
                            op @ (crate::dex::FragmentOp::SetArguments
                            | crate::dex::FragmentOp::GetArguments),
                        ) => {
                            frame.result =
                                self.fragment_arguments(p, frame.method, op, params, budget)?;
                            None
                        }
                        Call::Fragment(
                            op @ (crate::dex::FragmentOp::AddPreferences
                            | crate::dex::FragmentOp::FindPreference
                            | crate::dex::FragmentOp::RemovePreference
                            | crate::dex::FragmentOp::SetSummary
                            | crate::dex::FragmentOp::SetPreferenceClick),
                        ) => {
                            frame.result =
                                self.settings_call(p, frame.method, op, params, budget)?;
                            None
                        }
                        Call::Fragment(crate::dex::FragmentOp::OpenLink) => {
                            self.preference_start(p, frame.method, params, budget)?;
                            None
                        }
                        Call::Fragment(crate::dex::FragmentOp::StartForResult) => {
                            self.fragment_document(p, frame.method, params, budget)?;
                            None
                        }
                        Call::Fragment(op) => self.fragment_call(p, frame, op, params)?,
                        Call::ListenerInit(id) => {
                            budget.bind_listener(p, self, id, params)?;
                            None
                        }
                        Call::LayoutInit | Call::SetLayout => {
                            self.layout_call(target, params, budget, p.viewport)?;
                            None
                        }
                        Call::OnSelected => {
                            self.set_selection_listener(params, budget)?;
                            None
                        }
                        Call::SelectedPosition | Call::SpinnerCount => {
                            frame.result = Some(self.spinner_value(target, params)?);
                            None
                        }
                        Call::SelectPosition => {
                            self.spinner_position(params, budget)?;
                            None
                        }
                        Call::SetListener => {
                            self.set_click(params, budget)?;
                            None
                        }
                        Call::Key(op) => {
                            frame.result = Some(keys::call(op, params)?);
                            None
                        }
                        Call::Catalog(op) if op.lookup() => {
                            let Some(info) = self.catalog_lookup(p, op, params, budget)? else {
                                let guard = method
                                    .guard
                                    .filter(|g| {
                                        g.catches(frame.ip - 1, crate::dex::Fault::NoPackage)
                                    })
                                    .ok_or(Error::Framework)?;
                                frame.caught_exception = true;
                                frame.ip = usize::from(guard.handler);
                                continue;
                            };
                            frame.result = Some(info);
                            None
                        }
                        Call::Group(op) => {
                            if !monitor.permits(frame.method, params) {
                                return Err(Bad);
                            }
                            frame.result = self.group_call(p, op, params, budget)?;
                            None
                        }
                        Call::Catalog(op) if matches!(params.first(), Some(Value::Group(..))) => {
                            frame.result =
                                self.group_call(p, collections::list_op(op)?, params, budget)?;
                            None
                        }
                        Call::Catalog(op) => {
                            frame.result = Some(self.catalog_call(p, op, params, budget)?);
                            None
                        }
                        // Only a framework-created Bundle may accompany
                        // super.onCreate during a configuration change.
                        Call::BaseCreate if budget.recreating == Some(saved::Step::Create) => {
                            if !matches!(params, [Value::This, Value::Bundle(0)])
                                || !self.attached || self.created
                            {
                                return Err(Bad);
                            }
                            self.created = true;
                            None
                        }
                        Call::BasePhase(phase) => {
                            budget.super_phase(self.screen.phases[phase as usize], frame.method, phase, params)?;
                            None
                        }
                        Call::GetWindowAttributes | Call::SetWindowAttributes => {
                            frame.result = self.attributes(target, params)?;
                            None
                        }
                        Call::Window(op) => {
                            frame.result = self.window(op, params)?;
                            None
                        }
                        Call::BaseConfiguration => {
                            if !matches!(params, [Value::This, Value::Configuration])
                                || budget.configuration != Some(false)
                            {
                                return Err(Bad);
                            }
                            budget.configuration = Some(true);
                            None
                        }
                        Call::Span(op) => {
                            frame.result = self.span_call(p, op, params, budget)?;
                            None
                        }
                        Call::CustomView(op) => self.view_call(p, frame, op, params)?,
                        Call::Drawing(op) => {
                            frame.result = self.drawing_call(p, op, params, budget)?;
                            None
                        }
                        Call::JavaUri(op) => {
                            frame.result = match self.java_uri_call(p, op, params, budget) {
                                Ok(result) => result,
                                Err(java_uri::Failure::Syntax) if method.guard.is_some_and(|g|
                                    g.catches(frame.ip - 1, crate::dex::Fault::UriSyntax)) => {
                                    let handler = usize::from(method.guard.ok_or(Bad)?.handler);
                                    let tail = method.ops.get(handler..).ok_or(Bad)?;
                                    frame.caught_exception = matches!(tail.first(), Some(Op::DiscardException(_)));
                                    let tail = &tail[usize::from(frame.caught_exception)..];
                                    if let [Op::Return(Some(register))] = tail
                                        && frame.get(*register)? != Value::Int(0) {
                                        return Err(Bad);
                                    }
                                    frame.ip = handler;
                                    None
                                }
                                Err(other) => return Err(other.uncaught()),
                            };
                            None
                        }
                        Call::Regex(op) => {
                            frame.result = Some(self.regex_call(p, op, params, budget)?);
                            None
                        }
                        Call::Notification(op) => {
                            frame.result = self.notification_call(p, op, params, budget)?;
                            None
                        }
                        Call::Install(op) => {
                            frame.result = self.install_call(p, op, params, budget)?;
                            None
                        }
                        Call::Download(op) => {
                            frame.result = self.download_call(p, op, params, budget)?;
                            None
                        }
                        Call::Character(op) => {
                            frame.result = self.char_call(p, op, params, budget, frame)?;
                            None
                        }
                        Call::Bytes(op) => {
                            frame.result = self.byte_call(p, op, params, budget, frame)?;
                            None
                        }
                        Call::File(op) if budget.install.for_output(op, params) => {
                            budget.session_output(op, params)?;
                            frame.result = None;
                            None
                        }
                        Call::File(op) => {
                            match self.file_call(p, op, params, budget) {
                                Ok(value) => frame.result = value,
                                Err(files::Failure::Runtime(e)) => return Err(e),
                                Err(files::Failure::Checked(fault)) => {
                                    let guard = method
                                        .guard
                                        .filter(|g| g.catches(frame.ip - 1, fault))
                                        .ok_or(Bad)?;
                                    frame.caught_exception = true;
                                    frame.ip = usize::from(guard.handler);
                                    continue;
                                }
                            }
                            None
                        }
                        Call::Network(op) => {
                            frame.result = Some(network::query(p, op, params)?);
                            None
                        }
                        Call::Looper(crate::dex::LooperOp::Run) => {
                            Some(budget.direct_task(p, self, params)?)
                        }
                        Call::Looper(op) => {
                            frame.result = self.looper_call(p, op, params, budget, frame)?;
                            None
                        }
                        Call::GetRuntime | Call::AvailableProcessors => {
                            frame.result = Some(budget.runtime_call(target, params)?);
                            None
                        }
                        Call::Civil(op) => {
                            frame.result = self.civil(p, op, params, budget)?;
                            None
                        }
                        Call::Millis(source) | Call::Nanos(source) => {
                            let sample =
                                budget.time(source, matches!(target, Call::Millis(_)), params)?;
                            self.numbers.sample_clock(p, frame, sample)?;
                            frame.result = Some(sample);
                            None
                        }
                        Call::Decimal(op) => {
                            frame.result = Some(self.decimal_call(p, op, params, budget)?);
                            None
                        }
                        Call::Vector(op) => {
                            frame.result = self.vectors.run(op, params, budget)?;
                            None
                        }
                        Call::Sensor(op) => {
                            frame.result = self.sensor_call(op, params)?;
                            None
                        }
                        Call::Haptic(op) => {
                            frame.result = self.haptic_call(p, op, params, budget)?;
                            None
                        }
                        Call::Power(op) => {
                            frame.result = self.power_call(p, op, params, budget)?;
                            None
                        }
                        Call::TypedInit => {
                            let [receiver] = params else { return Err(Bad) };
                            budget.init_typed(*receiver)?;
                            frame.result = None;
                            None
                        }
                        Call::Display(op) => {
                            frame.result = Some(self.display_call(p, op, params, budget)?);
                            None
                        }
                        Call::Camera(op) => {
                            frame.result = self.camera_call(p, op, params, budget)?;
                            None
                        }
                        Call::Web(op) => {
                            frame.result = self.web_call(p, op, params, budget)?;
                            None
                        }
                        Call::FilledInts => {
                            frame.result =
                                Some(self.new_ints(frame, params.len() as i32, params)?);
                            None
                        }
                        Call::FilledStrings => {
                            frame.result = Some(budget.string_array(params.to_vec())?);
                            None
                        }
                        Call::FilledArray
                        | Call::GetClass
                        | Call::ClassName
                        | Call::GetClassLoader
                        | Call::LoadClass
                        | Call::Format
                        | Call::GetApplication
                        | Call::ApplicationContext
                        | Call::GetPackageName
                        | Call::GetResources
                        | Call::ResourceString
                        | Call::ResourceStringArray
                        | Call::ResourceFormat
                        | Call::Resolver
                        | Call::SecureSetting
                        | Call::GetService
                        | Call::GetClip
                        | Call::CopyText
                        | Call::NewClip
                        | Call::SetClip
                        | Call::MakeToast
                        | Call::MakeTextToast
                        | Call::ShowToast
                        | Call::Integer
                        | Call::IntegerValue
                        | Call::ObjectInit => {
                            frame.result = self.platform(p, target, params, budget)?;
                            None
                        }
                        Call::Drop(op) => {
                            if let Some(kind) =
                                budget.transfer.as_ref().and_then(|g| g.fault(op, params))
                            {
                                let guard = method
                                    .guard
                                    .filter(|g| g.catches(frame.ip - 1, kind))
                                    .ok_or(Bad)?;
                                frame.caught_exception = true;
                                frame.ip = usize::from(guard.handler);
                                continue;
                            }
                            frame.result = self.drop_call(p, op, params, budget)?;
                            None
                        }
                        Call::Strings(op) => {
                            if op == crate::dex::StringOp::ParseDecimal
                                && let Some(guard) = method
                                    .guard
                                    .filter(|g| g.catches(frame.ip - 1, crate::dex::Fault::Number))
                            {
                                // R8 may remove move-exception for an unused
                                // exception. D8 may instead keep the discard.
                                frame.result = None;
                                if self.guarded_decimal(p, params, budget)?.is_none() {
                                    frame.ip = usize::from(guard.handler);
                                    frame.caught_exception = matches!(
                                        method.ops.get(frame.ip),
                                        Some(Op::DiscardException(_))
                                    );
                                    continue;
                                }
                            } else {
                                frame.result = self.text_operation(p, op, params, budget)?;
                            }
                            None
                        }
                        Call::Navigate(op) => {
                            if op == crate::dex::Navigation::Start
                                && budget.unresolved_folder(params)
                            {
                                let handler = method
                                    .guard
                                    .filter(|g| {
                                        g.catches(frame.ip - 1, crate::dex::Fault::NoActivity)
                                    })
                                    .ok_or(Bad)?
                                    .handler;
                                let Some(Op::Return(Some(r))) =
                                    method.ops.get(usize::from(handler))
                                else {
                                    return Err(Bad);
                                };
                                if frame.get(*r)?.int()? != 0 {
                                    return Err(Bad);
                                }
                                frame.ip = usize::from(handler);
                                continue;
                            }
                            frame.result = self.navigate(p, op, params, budget)?;
                            None
                        }
                        Call::DebugLog => {
                            frame.result = Some(self.debug_message(p, params, budget)?);
                            None
                        }
                        Call::Preferences(op) => {
                            frame.result = self.preference(p, op, params, budget)?;
                            // On this thread Android notifies before apply
                            // returns. Nested writes share the event budget.
                            self.preference_frame(p, budget)?
                        }
                        Call::AdapterInit
                        | Call::SetAdapter
                        | Call::SetDropDown
                        | Call::BindAdapter(_) => {
                            budget.adapter(self, p, target, params)?;
                            None
                        }
                        Call::SetProgress | Call::SetMaximum | Call::Increment => {
                            let id = params.first().copied().ok_or(Bad)?.object()?;
                            let value = params.get(1).copied().ok_or(Bad)?.int()?;
                            self.set_meter(p, id, target, value, false)?
                        }
                        Call::CheckRadio | Call::ClearRadio => {
                            let group = params.first().copied().ok_or(Bad)?.object()?;
                            let id = if target == Call::ClearRadio {
                                -1
                            } else {
                                params.get(1).copied().ok_or(Bad)?.int()?
                            };
                            self.check_radio(p, group, id)?
                        }
                        Call::SetChecked | Call::Toggle => {
                            let target_id = params.first().copied().ok_or(Bad)?.object()?;
                            let checked = if target == Call::SetChecked {
                                Some(params.get(1).copied().ok_or(Bad)?.int()? != 0)
                            } else {
                                None
                            };
                            self.set_checked(p, target_id, checked)?
                        }
                        _ => {
                            frame.result =
                                self.framework(p, target, params, &mut budget.text_bytes)?;
                            None
                        }
                    };
                    if let Some(next) = next {
                        if stack.len() >= FRAMES {
                            return Err(Error::Budget);
                        }
                        let method = next.method;
                        stack.push(next);
                        if let Some(&(init, marker)) = p.data_initializers.get(&method)
                            && *self.fields.get(usize::from(marker)).ok_or(Bad)? == Value::Int(0)
                        {
                            if stack.len() >= FRAMES {
                                return Err(Error::Budget);
                            }
                            stack.push(Frame::new(p, init, &[])?);
                        }
                    }
                }
                Op::Return(_) | Op::WideReturn(_) => {
                    if monitor.held() {
                        return Err(Bad);
                    }
                    let value = match op {
                        Op::Return(r) => r.map(|r| frame.get(r)).transpose()?,
                        Op::WideReturn(r) => Some(Value::Long(frame.long(r)?)),
                        _ => return Err(Bad),
                    };
                    if p.application
                        .as_ref()
                        .is_some_and(|a| a.initializers.contains(&frame.method))
                    {
                        if value.is_some() || self.attached || self.initialized || self.created {
                            return Err(Bad);
                        }
                        self.numbers.finish(p, frame)?;
                        continue;
                    }
                    if p.application
                        .as_ref()
                        .is_some_and(|a| a.settings == Some(frame.method))
                    {
                        if value.is_some() {
                            return Err(Bad);
                        }
                        self.numbers.finish_settings(p, &mut stack)?;
                        continue;
                    }
                    if budget.starting_task.is_some() {
                        if value.is_some() {
                            return Err(Bad);
                        }
                        self.finish_task(p, &mut stack, budget)?;
                        continue;
                    }
                    if self.initializing_provider(p, frame.method) {
                        if value.is_some() {
                            return Err(Bad);
                        }
                        self.finish_provider_static(p, frame)?;
                        continue;
                    }
                    // The inherited attachInfo calls onCreate synchronously.
                    // Its return descriptor is void and the Boolean result
                    // has to be checked before resuming the DEX override.
                    let value = if self.provider == Some(factory::ProviderPhase::Attached)
                        && p.provider.as_ref().is_some_and(|plan| {
                            plan.attach.is_some() && plan.create == frame.method
                        }) {
                        if value != Some(Value::Int(1)) {
                            return Err(Bad);
                        }
                        self.provider = Some(factory::ProviderPhase::Ready);
                        None
                    } else {
                        value
                    };
                    let value = if let Some(kind) = frame.component {
                        if value.is_some() || self.constructor(p, kind)? != Some(frame.method) {
                            return Err(Bad);
                        }
                        Some(self.component_created(kind)?)
                    } else {
                        value
                    };
                    if let Some(member) = frame.member {
                        self.finish_instance(member, value)?;
                    }
                    if matches!(value, Some(Value::Instance(_) | Value::Ints(_))) {
                        return Err(Bad);
                    }
                    if let Some(target) = stack.pop().ok_or(Bad)?.broadcasting {
                        self.objects.get_mut(target).ok_or(Bad)?.broadcasting = false;
                    }
                    if let Some(caller) = stack.last_mut() {
                        caller.result = value
                    } else {
                        budget.files.finish(&mut self.preferences)?;
                        return Ok(value);
                    }
                }
            }
        }
        Err(Error::Budget)
    }
}

#[cfg(not(any(target_os = "uefi", all(target_os = "none", target_arch = "aarch64"))))]
pub(crate) fn unary(op: crate::dex::Unary, x: i32) -> i32 {
    use crate::dex::Unary;
    match op {
        Unary::NegInt => x.wrapping_neg(),
        Unary::NotInt => !x,
        // Flip just the sign, preserving even signalling NaN payloads.
        Unary::NegFloat => x ^ i32::MIN,
        Unary::IntToFloat => (x as f32).to_bits() as i32,
        // Both Java and Rust saturate at the integer bounds and map NaN to zero.
        Unary::FloatToInt => f32::from_bits(x as u32) as i32,
        Unary::IntToByte => i32::from(x as i8),
        Unary::IntToChar => i32::from(x as u16),
        Unary::IntToShort => i32::from(x as i16),
    }
}

#[cfg(not(any(target_os = "uefi", all(target_os = "none", target_arch = "aarch64"))))]
pub(crate) fn compare_float(x: i32, y: i32, nan_greater: bool) -> i32 {
    // Both signs of zero have key zero. Signed magnitudes order all
    // other numbers, including subnormals, independently of FP modes.
    let key = |n: i32| {
        let magnitude = n & i32::MAX;
        (magnitude <= 0x7f80_0000).then_some(if n < 0 { -magnitude } else { magnitude })
    };
    match (key(x), key(y)) {
        (Some(a), Some(b)) => a.cmp(&b) as i32,
        _ if nan_greater => 1,
        _ => -1,
    }
}

#[cfg(not(any(target_os = "uefi", all(target_os = "none", target_arch = "aarch64"))))]
pub(crate) fn arithmetic(op: u8, x: i32, y: i32) -> Result<i32> {
    Ok(match op {
        0 => x.wrapping_add(y),
        1 => x.wrapping_sub(y),
        2 => x.wrapping_mul(y),
        3 if y != 0 => x.wrapping_div(y),
        4 if y != 0 => x.wrapping_rem(y),
        5 => x & y,
        6 => x | y,
        7 => x ^ y,
        8 => x.wrapping_shl(y as u32),
        9 => x.wrapping_shr(y as u32),
        10 => (x as u32).wrapping_shr(y as u32) as i32,
        // Binary 32-bit float opcodes, including their two-address forms.
        22..=25 => {
            let x = f32::from_bits(x as u32);
            let y = f32::from_bits(y as u32);
            let result = match op {
                22 => x + y,
                23 => x - y,
                24 => x * y,
                _ => x / y,
            };
            result.to_bits() as i32
        }
        _ => return Err(Bad),
    })
}
