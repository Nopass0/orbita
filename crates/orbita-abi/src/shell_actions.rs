//! Declarative v1 shell actions, shared by the editor, SDK and compositor.
//!
//! Names are case-sensitive. A registration authorizes a visible **button** for a
//! particular surface. It does not give a file an API for invoking that action.

/// Slots available to a shell layout. Their order defines the v1 document.
pub const SLOTS: [&str; 7] = [
    "dock",
    "launcher",
    "panel",
    "window",
    "phone",
    "phone-dock",
    "quick",
];

/// Window management commands. A layout must keep the close button.
pub const WINDOW: [&str; 3] = ["minimize", "maximize", "close"];

/// Personal status and notification controls.
pub const PANEL: [&str; 7] = ["keyboard", "network", "volume", "desktop", "notifications", "cellular", "battery"];

/// Indicators in the trailing phone status group. The fallback controls
/// glyph is used when there is no battery or mobile radio.
pub const PHONE_STATUS: [&str; 4] = ["cellular", "wired", "battery", "controls"];

/// Phone task switcher. The header requires a title. The two footer
/// slots are optional and follow their order in the shell layout.
pub const PHONE_RECENTS: [&str; 5] = ["icon", "title", "close", "pages", "hint"];

/// Named destinations are resolved by the shell, including built-in shortcuts.
pub const DESTINATIONS: [&str; 23] = [
    "about",
    "files",
    "terminal",
    "monitor",
    "settings",
    "editor",
    "calculator",
    "browser",
    "photos",
    "video",
    "packages",
    "downloads",
    "network",
    "display",
    "appearance",
    "desktop",
    "sound",
    "security",
    "phone",
    "camera",
    "contacts",
    "paint",
    "office",
];

/// Dock pins accept only applications and the app picker. There are no
/// untyped paths or command strings in the action vocabulary.
pub const DOCK: [&str; 12] = [
    "launcher",
    "files",
    "terminal",
    "monitor",
    "settings",
    "editor",
    "calculator",
    "browser",
    "video",
    "packages",
    "photos",
    "phone",
];

/// Optional home screen widgets, ordered left to right. The digital
/// clock occupies the whole row on legacy layouts.
pub const PHONE_WIDGETS: [&str; 3] = ["clock", "calendar", "digital"];

/// Buttons in the phone Control Center. Reordering or hiding one cannot
/// grant actions outside this list.
pub const PHONE_CONTROLS: [&str; 11] = [
    "network", "sound", "theme", "quiet", "night-light", "animations", "display", "mute", "airplane",
    "rotation-lock", "camera",
];

/// Round buttons under the phone level controls.
pub const PHONE_BUTTONS: [&str; 7] = ["notifications", "display", "mute", "clock", "recent", "search", "lock"];

/// Continuous level controls offered by the phone compositor.
pub const PHONE_LEVELS: [&str; 2] = ["brightness", "volume"];

/// Rows of the home screen customization sheet, in display order.
pub const PHONE_CUSTOMIZE: [&str; 9] = ["icons", "tone", "accent", "size", "glass", "wallpaper", "spectrum", "sample-wallpaper", "labels"];

/// Optional sections offered by the interactive control-center editor.
pub const CENTER_EDITOR: [&str; 5] = ["controls", "buttons", "levels", "quick", "notices"];

/// Appearance switches for the notification history.
pub const NOTICE_OPTIONS: [&str; 4] = ["preview", "time", "badges", "compact"];

/// Allowed quick settings in the control center.
pub const QUICK: [&str; 6] = [
    "network",
    "quiet",
    "night-light",
    "theme",
    "display",
    "sound",
];

/// Named navigation destinations in the settings app.
pub const SETTINGS: [&str; 11] = [
    "display",
    "appearance",
    "network",
    "notifications",
    "security",
    "account",
    "about",
    "language",
    "desktop",
    "sound",
    "developer",
];

/// Controls offered in the developer section of Settings.
pub const DEVELOPER_OPTIONS: [&str; 6] = ["mode", "terminal", "usb", "performance", "modules", "animations"];

/// Independently moveable parts of the personalization panel.
pub const APPEARANCE: [&str; 5] = ["theme", "accent", "wallpaper", "effects", "interface"];

/// Groups of desktop preferences. Interface editing must remain accessible.
pub const DESKTOP_OPTIONS: [&str; 7] = [
    "panel",
    "launcher",
    "dock",
    "pointer",
    "icons",
    "sounds",
    "interface",
];

/// Groups of display preferences. The actual output information is mandatory.
pub const DISPLAY_OPTIONS: [&str; 11] = [
    "battery", "monitor", "frequency", "night-light", "scale", "brightness",
    "adaptive", "auto-rotate", "sensors", "haptics", "idle-dim",
];

/// Sections available on the network settings page.
pub const NETWORK_OPTIONS: [&str; 6] = ["cellular", "airplane", "nearby", "vpn", "ethernet", "wireless"];

/// Editable groups inside the monitor panel. Each slider or menu applies
/// to the selected connector and never supplies a path or command string.
pub const MONITOR_ACTIONS: [&str; 10] = [
    "arrange", "identify", "role", "resolution", "aspect", "zoom", "rotate", "fps-limit", "hdr", "diagnostics",
];

/// Destinations available in Files. They never accept file paths.
pub const FILES_PLACES: [&str; 6] = [
    "home", "projects", "downloads", "pictures", "documents", "root",
];

/// Stable identifiers for the tags in the Files sidebar.
pub const FILES_TAGS: [&str; 8] = [
    "work", "archive", "favorite", "urgent", "personal", "design", "code", "media",
];

/// Sections of the Files navigation sidebar.
pub const FILES_NAV: [&str; 3] = [
    "places", "tags", "storage",
];

/// Commands available in the Files toolbar.
pub const FILES_TOOLS: [&str; 8] = [
    "back", "forward", "location", "search", "grid", "list", "parent", "sort",
];

/// Commands for the compact Files toolbar and phone.
pub const FILES_PHONE: [&str; 5] = [
    "places", "back", "location", "search", "options",
];

/// Toolbar actions over the readout.
pub const CALCULATOR_TOOLS: [&str; 4] = [
    "mode", "angle", "copy", "history",
];

/// Memory register operations available on both keyboards.
pub const CALCULATOR_MEMORY: [&str; 5] = [
    "clear", "recall", "add", "subtract", "store",
];

/// Standard keypad including decimal square root.
pub const CALCULATOR_STANDARD: [&str; 24] = [
    "percent", "entry", "clear", "erase", "inverse", "square", "root", "divide", "7", "8",
    "9", "multiply", "4", "5", "6", "minus", "1", "2", "3", "plus", "sign", "0",
    "decimal", "equals",
];

/// Scientific keypad. Shift and hyperbolic operate locally in this view.
pub const CALCULATOR_SCIENCE: [&str; 40] = [
    "second", "sin", "cos", "tan", "hyperbolic", "pi", "e", "abs", "clear", "erase",
    "square", "inverse", "root", "percent", "factorial", "power", "open", "close",
    "entry", "divide", "log", "7", "8", "9", "multiply", "ln", "4", "5", "6", "minus",
    "exp", "1", "2", "3", "plus", "ten", "sign", "0", "decimal", "equals",
];

/// History actions for previously completed calculations.
pub const CALCULATOR_HISTORY: [&str; 4] = [
    "older", "newer", "clear", "close",
];

/// Registered controls for the photos-tools section of Photos.
pub const PHOTOS_TOOLS: [&str; 12] = [
    "gallery", "previous", "next", "favorite", "rotate", "play", "info", "menu", "save", "fit", "folder", "fullscreen",
];

/// Registered controls for the photos-status section of Photos.
pub const PHOTOS_STATUS: [&str; 9] = [
    "strip", "fit", "smaller", "scale", "larger", "fullscreen", "info", "actual", "rotate",
];

/// Registered controls for the photos-top section of Photos.
pub const PHOTOS_TOP: [&str; 6] = [
    "gallery", "title", "menu", "info", "favorite", "fit",
];

/// Registered controls for the photos-phone section of Photos.
pub const PHOTOS_PHONE: [&str; 10] = [
    "save", "favorite", "info", "rotate", "play", "previous", "next", "folder", "fit", "menu",
];

/// Registered controls for the photos-menu section of Photos.
pub const PHOTOS_MENU: [&str; 15] = [
    "save", "rotate", "left", "actual", "fit", "favorite", "info", "play", "strip", "folder", "copy", "wallpaper", "refresh", "style", "fullscreen",
];

/// Monitor pages. A template can change their order, never synthesize readings.
pub const MONITOR_TABS: [&str; 2] = ["activity", "sensors"];
/// Local layout editor for the monitor.
pub const MONITOR_HEADER: [&str; 1] = ["style"];
/// Measurements obtained from the renderer and platform.
pub const MONITOR_ACTIVITY: [&str; 8] = [
    "cpu-time", "render", "primitives", "captures", "gpu", "cores", "memory", "uptime",
];
/// Per-session controls. Rendering a view never changes an option.
pub const MONITOR_OPTIONS: [&str; 3] = ["automatic", "rotate", "proximity"];
/// Sensor channels allowed in the local tool.
pub const MONITOR_READINGS: [&str; 10] = [
    "light", "distance", "gravity", "gyro", "magnetic", "temperature", "pressure", "humidity", "steps", "position",
];

/// Views of the system dialer. Opening one never dials a number.
pub const DIALER_TABS: [&str; 3] = ["history", "keypad", "contacts"];

/// Idle keypad controls. The actual call requires a fresh user gesture.
pub const DIALER_TOOLS: [&str; 3] = ["paste", "dial", "copy"];

/// Buttons presented when a new call arrives.
pub const DIALER_RING: [&str; 2] = ["decline", "answer"];

/// Actions on a connected phone call.
pub const DIALER_LINE: [&str; 3] = ["tones", "hangup", "copy"];

/// Header actions on the recent calls list.
pub const DIALER_HISTORY: [&str; 2] = ["clear", "style"];

/// Contact list toolbar.
pub const DIALER_DIRECTORY: [&str; 2] = ["new", "style"];

/// Contact list filters.
pub const DIALER_FILTER: [&str; 3] = ["all", "favorites", "blocked"];

/// Safe actions on a selected contact. Keypad only fills the number.
pub const DIALER_PERSON: [&str; 3] = ["keypad", "copy", "favorite"];

/// Contact form actions.
pub const DIALER_EDIT: [&str; 2] = ["cancel", "save"];

/// Inbound number rules and removal. Both require confirmation.
pub const DIALER_RULES: [&str; 2] = ["block", "remove"];

/// Keypad, including two keys which send star and hash during a call.
pub const DIALER_KEYS: [&str; 12] = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "prefix", "0", "erase"];

/// Shortcuts shown above the number field.
pub const DIALER_HEADER: [&str; 2] = ["network", "style"];

/// Registered controls for the photos-library section of Photos.
pub const PHOTOS_LIBRARY: [&str; 11] = [
    "all", "starred", "folder", "refresh", "style", "pictures", "videos", "albums", "search", "options", "audio",
];

/// Global library actions and ordering choices.
pub const PHOTOS_OPTIONS: [&str; 11] = [
    "new-album", "remove-album", "source", "name", "clips-first", "density", "folder", "refresh", "style", "search", "camera",
];

/// A menu for a single selected item in the library.
pub const PHOTOS_ITEM: [&str; 7] = [
    "open", "favorite", "choose-album", "new-album", "folder", "copy", "share-app",
];

/// Ordered regions in a recording row. Only play toggles in place.
pub const PHOTOS_RECORDING: [&str; 4] = ["artwork", "open", "time", "play"];

/// Actions for the virtual camera viewfinder.
pub const PHOTOS_CAMERA: [&str; 5] = ["back", "timer", "grid", "zoom", "video"];

/// Camera shutter, recent shot and reflection toggle.
pub const PHOTOS_CAPTURE: [&str; 3] = ["recent", "shutter", "mirror"];

/// Aspect ratios available in the camera preview.
pub const PHOTOS_FRAMING: [&str; 3] = ["sensor", "square", "portrait"];

/// Ordered camera modes shown on tall viewfinders.
pub const PHOTOS_MODES: [&str; 2] = ["photo", "video"];

/// Allowed actions for video-sound in the native player.
pub const VIDEO_SOUND: [&str; 4] = [
    "mute", "volume", "folder", "captions",
];

/// Allowed actions for video-transport in the native player.
pub const VIDEO_TRANSPORT: [&str; 5] = [
    "previous", "play", "next", "rewind", "forward",
];

/// Allowed actions for video-tools in the native player.
pub const VIDEO_TOOLS: [&str; 8] = [
    "speed", "loop", "captions", "fullscreen", "menu", "save", "fit", "library",
];

/// Allowed actions for video-phone in the native player.
pub const VIDEO_PHONE: [&str; 5] = [
    "rewind", "play", "forward", "previous", "next",
];

/// Allowed actions for video-menu in the native player.
pub const VIDEO_MENU: [&str; 13] = [
    "folder", "save", "captions", "loop", "fit", "speed", "info", "previous", "next", "mute", "style", "library", "ambient",
];

/// Optional actions for audio windows. Queue controls are only visible
/// after the user opens one of several recordings in the library.
pub const VIDEO_AUDIO: [&str; 5] = ["library", "speed", "loop", "queue", "menu"];

/// Suspend or cancel a local file import. Required in a custom loading row.
pub const VIDEO_OPENING: [&str; 2] = ["pause", "cancel"];

/// Mobile queue heading. File changes remain separate from queue edits.
pub const VIDEO_QUEUE_SHEET: [&str; 3] = ["play", "edit", "close"];

/// Menu actions specific to standalone recordings.
pub const VIDEO_AUDIO_MENU: [&str; 11] = [
    "library", "folder", "queue", "loop", "speed", "info", "previous", "next", "mute", "fullscreen", "style",
];

/// Desktop browser navigation and library controls.
pub const BROWSER_TOOLS: [&str; 14] = [
    "back", "forward", "refresh", "home", "address", "bookmark", "downloads", "menu", "find", "save", "history", "tabs", "bookmarks", "new",
];

/// Compact browser controls for the touch viewport.
pub const BROWSER_PHONE: [&str; 8] = [
    "back", "menu", "address", "refresh", "tabs", "forward", "bookmark", "new",
];

/// Explicit commands in the browser menu.
pub const BROWSER_MENU: [&str; 18] = [
    "new", "home", "forward", "bookmark", "bookmarks", "history", "downloads", "save", "copy", "find", "settings", "style", "tabs", "back", "refresh", "private", "extensions", "inspect",
];

/// Native browser inspector. A document cannot request these actions.
pub const BROWSER_INSPECT: [&str; 7] = [
    "elements",
    "styles",
    "console",
    "network",
    "performance",
    "sources",
    "storage",
];

/// Debugger controls are private to a local, opt-in inspection session.
pub const BROWSER_DEBUG: [&str; 9] = [
    "previous", "next", "restart", "run", "step", "mark", "copy", "into", "out",
];

/// Local journal actions, always scoped to the active inspector and tab.
pub const BROWSER_LOG: [&str; 4] = ["filter", "copy", "save", "clear"];

/// Filters and ordering for completed requests in the native inspector.
pub const BROWSER_REQUESTS: [&str; 6] = ["all", "errors", "fetch", "media", "duration", "bytes"];

/// Quick links on a local new tab.
pub const BROWSER_HOME: [&str; 6] = [
    "bookmarks", "history", "downloads", "settings", "files", "readme",
];

/// Library and settings views.
pub const BROWSER_LIBRARY: [&str; 5] = [
    "bookmarks", "history", "downloads", "settings", "extensions",
];

/// Optional rows in the browser preferences panel.
pub const BROWSER_PREFERENCES: [&str; 10] = [
    "engine", "zoom", "styles", "history", "links", "scripts", "media", "external",
    "region", "hints",
];

/// Inline media controls. These commands act on an already decoded source
/// in the active tab, with no path, shell or network capability.
pub const BROWSER_MEDIA: [&str; 7] = [
    "play", "seek", "time", "mute", "volume", "quality", "captions",
];

/// Browser-owned information only. Saving and approval remain separate
/// actions which are unavailable to documents or downloaded bytecode.
pub const BROWSER_DOWNLOAD: [&str; 2] = ["file", "status"];

/// Registered controls for the terminal-tabs section.
pub const TERMINAL_TABS: [&str; 3] = [
    "new", "find", "menu",
];

/// Registered controls for the terminal-menu section.
pub const TERMINAL_MENU: [&str; 13] = [
    "new", "window", "close", "find", "history", "copy", "paste", "select", "clear", "larger", "smaller", "reset", "style",
];

/// Registered controls for the terminal-keys section.
pub const TERMINAL_KEYS: [&str; 8] = [
    "esc", "tab", "ctrl", "left", "right", "up", "down", "paste",
];

/// Read-only shortcuts in the empty phone terminal. No shell text or arguments.
pub const TERMINAL_START: [&str; 3] = ["help", "files", "processes"];

/// Paging, the current section label, search and dismissal of built-in help.
pub const TERMINAL_GUIDE: [&str; 5] = ["previous", "page", "next", "search", "close"];

/// Desktop toolbar commands in the editor.
pub const EDITOR_TOOLS: [&str; 9] = [
    "file", "edit", "view", "space", "undo", "redo", "find", "save", "options",
];

/// Compact editor controls.
pub const EDITOR_PHONE: [&str; 7] = [
    "open", "undo", "redo", "space", "find", "options", "save",
];

/// Local document and tab actions.
pub const EDITOR_FILE: [&str; 5] = [
    "new", "open", "save", "save-as", "close",
];

/// Editor actions only available for literal profile module sources.
pub const EDITOR_MODULE: [&str; 4] = [
    "module-reload", "module-watch", "module-unwatch", "module-stop",
];

/// Text, clipboard and search actions.
pub const EDITOR_EDIT: [&str; 10] = [
    "undo", "redo", "cut", "copy", "paste", "select", "find", "replace", "line", "share-text",
];

/// Reading and formatting commands.
pub const EDITOR_VIEW: [&str; 8] = [
    "wrap", "numbers", "highlight", "status", "larger", "smaller", "reset", "style",
];

/// Local Markdown reading mode. Only inert viewer commands and the
/// editor's existing source controls can be assigned to this section.
pub const EDITOR_READER: [&str; 7] = [
    "mode", "space", "find", "smaller", "reset", "larger", "options",
];

/// Information along the document footer.
pub const EDITOR_STATUS: [&str; 5] = [
    "position", "count", "zoom", "ending", "encoding",
];

/// Native, Android and console program catalogs.
pub const PACKAGES_TABS: [&str; 3] = ["orbita", "android", "console"];

/// Header controls shared by all program catalogs.
pub const PACKAGES_TOOLS: [&str; 3] = ["files", "style", "refresh"];

/// Reorderable, required rows describing the source and signer of an APK.
pub const ANDROID_ORIGIN: [&str; 3] = ["file", "upgrade", "certificate"];

/// Metadata fields on the Android review sheet.
pub const ANDROID_FACTS: [&str; 5] = ["version", "sdk", "dex", "activity", "permissions"];

/// Human actions. The review cannot omit confirmation or hide the back button.
pub const ANDROID_REVIEW: [&str; 3] = ["back", "remove", "confirm"];

/// User actions for a one-shot plain-text SEND handler.
pub const ANDROID_TEXT: [&str; 2] = ["cancel", "submit"];

/// Non-interactive rows of an app-local message. Scope always stays visible.
pub const ANDROID_MESSAGE: [&str; 2] = ["scope", "message"];

/// Fields of a local console program. No template value conveys trust.
pub const COMPAT_FACTS: [&str; 4] = ["format", "size", "memory", "interfaces"];

/// Both controls must be accessible. These actions cannot invoke a program
/// outside the current review or synthesize a user's decision.
pub const COMPAT_REVIEW: [&str; 2] = ["back", "run"];

/// Only an explicit foreground user can bind a personal file on stdin.
/// Neither metadata nor layout actions can start the interpreter.
pub const COMPAT_INPUT: [&str; 3] = ["choose", "reset", "cancel"];

/// Manage opens an independent confirmation. Only the foreground user
/// can accept or cancel the immutable file operation on the next page.
pub const COMPAT_PORTABLE: [&str; 3] = ["manage", "cancel", "confirm"];

/// Optional text export and return to argument editing. Done stays reachable.
pub const COMPAT_OUTPUT: [&str; 3] = ["copy", "done", "edit"];

/// Local choices in an isolated Win32 message box. An MB_OK dialog
/// omits the conditional Cancel action at render time.
pub const COMPAT_DIALOG: [&str; 2] = ["cancel", "accept"];

/// Root commands available only in a reviewed resource-backed Win32
/// dialog. A command must still be offered by the current invocation.
pub const COMPAT_WIZARD: [&str; 3] = ["cancel", "back", "next"];

/// Editable portions of the protected sign-in cover. The security
/// decision and credential prompt always remain owned by the desktop.
pub const ACCOUNT_COVER: [&str; 3] = ["lock", "date", "clock"];

/// PIN keypad. All keys must remain reachable.
pub const ACCOUNT_KEYS: [&str; 12] = [
    "1", "2", "3", "4", "5", "6", "7", "8", "9", "erase", "0", "continue",
];

/// Credential type selector for enrollment and password changes.
pub const ACCOUNT_METHODS: [&str; 2] = ["pin", "password"];

/// Account settings order. The controller independently checks permissions.
pub const ACCOUNT_OPTIONS: [&str; 10] = [
    "lock", "switch", "password", "timeout", "users", "root", "disable",
    "storage", "home", "style",
];

/// Whether `name` is a valid binding for `slot`.
///
/// ```
/// use orbita_abi::shell_actions::allows;
/// assert!(allows("phone-dock", "browser"));
/// assert!(!allows("window", "browser"));
/// ```
pub fn allows(slot: &str, name: &str) -> bool {
    // Additional desktop-only button, conditional on the verified boot medium.
    if name == "telegram" { return slot == "launcher"; }
    let actions: &[&str] = match slot {
        "dock" => &DOCK,
        "launcher" | "phone" | "phone-dock" => &DESTINATIONS,
        "window" => &WINDOW,
        "panel" => &PANEL,
        "quick" | "quick-more" => &QUICK,
        "center-editor" => &CENTER_EDITOR,
        "notice-options" => &NOTICE_OPTIONS,
        "phone-widgets" => &PHONE_WIDGETS,
        "phone-status" => &PHONE_STATUS,
        "phone-recents" => &PHONE_RECENTS,
        "phone-controls" | "phone-controls-more" => &PHONE_CONTROLS,
        "phone-levels" => &PHONE_LEVELS,
        "phone-customize" => &PHONE_CUSTOMIZE,
        "phone-buttons" | "phone-buttons-more" => &PHONE_BUTTONS,
        "phone-shortcuts" => &DESTINATIONS,
        "settings-nav" => &SETTINGS,
        "packages-tabs" => &PACKAGES_TABS,
        "packages-tools" => &PACKAGES_TOOLS,
        "android-origin" => &ANDROID_ORIGIN,
        "android-facts" => &ANDROID_FACTS,
        "android-review" => &ANDROID_REVIEW,
        "android-text" => &ANDROID_TEXT,
        "android-message" => &ANDROID_MESSAGE,
        "compat-facts" => &COMPAT_FACTS,
        "compat-review" => &COMPAT_REVIEW,
        "compat-input" => &COMPAT_INPUT,
        "compat-portable" => &COMPAT_PORTABLE,
        "compat-output" => &COMPAT_OUTPUT,
        "compat-dialog" => &COMPAT_DIALOG,
        "compat-wizard" => &COMPAT_WIZARD,
        "account-cover" => &ACCOUNT_COVER,
        "account-methods" => &ACCOUNT_METHODS,
        "account-keys" => &ACCOUNT_KEYS,
        "account-options" => &ACCOUNT_OPTIONS,
        "appearance" => &APPEARANCE,
        "desktop-options" => &DESKTOP_OPTIONS,
        "display-options" => &DISPLAY_OPTIONS,
        "network-options" => &NETWORK_OPTIONS,
        "developer-options" => &DEVELOPER_OPTIONS,
        "monitor-actions" => &MONITOR_ACTIONS,
        "files-places" => &FILES_PLACES,
        "files-tags" => &FILES_TAGS,
        "files-nav" => &FILES_NAV,
        "files-tools" => &FILES_TOOLS,
        "files-phone" => &FILES_PHONE,
        "calculator-tools" => &CALCULATOR_TOOLS,
        "calculator-memory" => &CALCULATOR_MEMORY,
        "calculator-standard" => &CALCULATOR_STANDARD,
        "calculator-science" => &CALCULATOR_SCIENCE,
        "calculator-history" => &CALCULATOR_HISTORY,
        "photos-tools" => &PHOTOS_TOOLS,
        "photos-status" => &PHOTOS_STATUS,
        "photos-top" => &PHOTOS_TOP,
        "photos-phone" => &PHOTOS_PHONE,
        "photos-menu" => &PHOTOS_MENU,
        "photos-library" => &PHOTOS_LIBRARY,
        "photos-options" => &PHOTOS_OPTIONS,
        "photos-item" => &PHOTOS_ITEM,
        "photos-recording" => &PHOTOS_RECORDING,
        "photos-camera" => &PHOTOS_CAMERA,
        "photos-capture" => &PHOTOS_CAPTURE,
        "photos-framing" => &PHOTOS_FRAMING,
        "photos-modes" => &PHOTOS_MODES,
        "monitor-tabs" => &MONITOR_TABS,
        "monitor-header" => &MONITOR_HEADER,
        "monitor-activity" => &MONITOR_ACTIVITY,
        "monitor-options" => &MONITOR_OPTIONS,
        "monitor-readings" => &MONITOR_READINGS,
        "dialer-tabs" => &DIALER_TABS,
        "dialer-tools" => &DIALER_TOOLS,
        "dialer-header" => &DIALER_HEADER,
        "dialer-keys" => &DIALER_KEYS,
        "dialer-ring" => &DIALER_RING,
        "dialer-line" => &DIALER_LINE,
        "dialer-history" => &DIALER_HISTORY,
        "dialer-directory" => &DIALER_DIRECTORY,
        "dialer-filter" => &DIALER_FILTER,
        "dialer-person" => &DIALER_PERSON,
        "dialer-edit" => &DIALER_EDIT,
        "dialer-rules" => &DIALER_RULES,
        "video-sound" => &VIDEO_SOUND,
        "video-transport" => &VIDEO_TRANSPORT,
        "video-tools" => &VIDEO_TOOLS,
        "video-phone" => &VIDEO_PHONE,
        "video-menu" => &VIDEO_MENU,
        "video-audio" => &VIDEO_AUDIO,
        "video-audio-menu" => &VIDEO_AUDIO_MENU,
        "video-queue" => &VIDEO_TRANSPORT,
        "video-opening" => &VIDEO_OPENING,
        "video-queue-sheet" => &VIDEO_QUEUE_SHEET,
        "browser-tools" => &BROWSER_TOOLS,
        "browser-phone" => &BROWSER_PHONE,
        "browser-menu" => &BROWSER_MENU,
        "browser-inspect" => &BROWSER_INSPECT,
        "browser-log" => &BROWSER_LOG,
        "browser-requests" => &BROWSER_REQUESTS,
        "browser-debug" => &BROWSER_DEBUG,
        "browser-home" => &BROWSER_HOME,
        "browser-library" => &BROWSER_LIBRARY,
        "browser-preferences" => &BROWSER_PREFERENCES,
        "browser-media" => &BROWSER_MEDIA,
        "browser-download" => &BROWSER_DOWNLOAD,
        "terminal-tabs" => &TERMINAL_TABS,
        "terminal-menu" => &TERMINAL_MENU,
        "terminal-keys" => &TERMINAL_KEYS,
        "terminal-start" => &TERMINAL_START,
        "terminal-guide" => &TERMINAL_GUIDE,
        "editor-tools" => &EDITOR_TOOLS,
        "editor-phone" => &EDITOR_PHONE,
        "editor-file" => &EDITOR_FILE,
        "editor-module" => &EDITOR_MODULE,
        "editor-edit" => &EDITOR_EDIT,
        "editor-view" => &EDITOR_VIEW,
        "editor-status" => &EDITOR_STATUS,
        "editor-reader" => &EDITOR_READER,
        _ => return false,
    };
    actions.contains(&name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slots_cannot_gain_arbitrary_actions() {
        for slot in SLOTS.into_iter().chain([
            "settings-nav",
            "packages-tabs", "packages-tools", "android-facts", "android-review", "android-message",
            "account-cover", "account-methods", "account-keys", "account-options",
            "appearance",
            "desktop-options",
            "display-options",
            "monitor-actions",
            "browser-tools", "browser-phone", "browser-menu", "browser-home", "browser-library", "browser-inspect", "browser-log", "browser-requests", "browser-debug",
            "terminal-tabs", "terminal-menu", "terminal-keys", "terminal-start", "terminal-guide",
            "editor-tools", "editor-phone", "editor-file", "editor-edit", "editor-view", "editor-status", "editor-reader",
        ]) {
            for key in [
                "",
                "launch",
                "native",
                "sh",
                "files /tmp/a",
                "https://orbita",
                "SOUND",
            ] {
                assert!(!allows(slot, key));
            }
        }
        assert!(allows("browser-menu","inspect"));
        assert!(allows("browser-inspect","network"));
        assert!(allows("browser-inspect","sources"));
        assert!(allows("browser-debug","step"));
        assert!(allows("browser-debug","into"));
        assert!(allows("browser-debug","out"));
        assert!(!allows("browser-debug","execute"));
        assert!(allows("browser-log","save"));
        assert!(allows("browser-requests","errors"));
        assert!(allows("browser-requests","duration"));
        assert!(!allows("browser-requests","save"));
        assert!(!allows("browser-requests","clear"));
        assert!(!allows("browser-log","execute"));
        assert!(!allows("browser-inspect","paste"));
        assert!(allows("phone-recents", "close"));
        assert!(allows("phone-recents", "pages"));
        assert!(!allows("phone-recents", "launch"));
        assert!(!allows("phone-recents", "camera"));
        assert!(allows("dock", "launcher"));
        assert!(allows("launcher", "telegram"));
        for surface in ["dock", "phone", "phone-dock", "phone-shortcuts", "panel"] {
            assert!(!allows(surface, "telegram"));
        }
        assert!(allows("quick", "quiet"));
        assert!(!allows("quick", "close"));
        assert!(!allows("dock", "appearance"));
        assert!(!allows("phone", "minimize"));
        assert!(!allows("unknown", "close"));
    }
}
