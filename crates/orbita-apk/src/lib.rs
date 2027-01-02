//! A small, isolated Android application profile for Orbita.
//!
//! Inspecting and installing only validate bytes. The caller must explicitly
//! launch an activity. On UEFI and Orbita Phone ARM64, methods execute in a private
//! native process. The host implementation is a reference for tests.
//! No application can issue arbitrary filesystem, network or JNI calls.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod activity;
mod device;
mod dex;
pub use device::DeviceProfile;
mod headers;
mod manifest;
#[cfg(any(
    test,
    feature = "stream-launch",
    target_os = "uefi",
    all(target_os = "none", target_arch = "aarch64")
))]
pub mod native;
#[cfg(feature = "stream-launch")]
mod providers;
mod resources;
mod signature;
#[cfg(feature = "storage")]
pub mod storage;
mod calendar;
mod time_zone;
pub use time_zone::TimeZone;
mod xml;

pub use activity::{
    APK_MIME, Activity, Battery, BatteryStatus, BrowserReply, BrowserRoute, CameraRequest,
    SensorChannels, SensorKind, SensorSample, SensorSource, Vibration, Vibrator,
    CameraThumbnail, Download, ExternalIntent, Foreground, FrameLayout, KeyCode, KeyEvent,
    CanvasBitmap, TouchAction, MAX_DROP_BYTES, MAX_KEY_EVENTS, MediaBitmap, MediaRequest, Network, Preferences, ShareText,
    NotificationAction, NotificationChange, NotificationKey, TextInput, Toast, View, Viewport, VisiblePackage, WebRequest, Widget,
};
#[cfg(any(unix, windows))]
pub use dex::AndroidApi;
pub use dex::{
    ActivityLinks, ArrayCall, ArrayLinks, ArrayMethod, ClassLocation, ConstructorLink, DexClass,
    DexIndex, DexMethod, InitialField, ModuleClass, ModuleLink, ProviderCode, SignedClassPath,
    SignedModules, SignedStartup, StartupClass,
};
pub use headers::Diagnostic;
pub use resources::{
    MenuItem, OptionsMenu, Preference, PreferenceKind, PreferenceScreen, WindowTheme,
};
pub use signature::{Preview, Signature};
#[cfg(feature = "stream-launch")]
pub use signature::{PreviewContent, PreviewDigest, PreviewScan};
pub use signature::{SignatureError, SignedReads, VerifiedSignature};

use alloc::{borrow::Cow, format, string::String, sync::Arc, vec::Vec};
use orbita_zip::Archive;

/// Maximum input size before reading an APK into the desktop.
pub const MAX_APK: usize = orbita_zip::MAX_ARCHIVE;
/// A package shares all DEX resource budgets across its executable files.
const DEX_LIMIT: usize = 4 * 1024 * 1024;
const DEX_NAMES: [&str; 4] = [
    "classes.dex",
    "classes2.dex",
    "classes3.dex",
    "classes4.dex",
];
/// Installed APKs live under this alias within the current user's home.
pub const DIRECTORY: &str = "/home/user/Android";
/// Maximum number of installed packages listed in a profile.
pub const MAX_INSTALLED: usize = 24;

/// Check the bounded ZIP directory without expanding any entries. This
/// only chooses a download extension. It does not authenticate a publisher,
/// validate manifest contents or authorize installation or execution.
pub fn download_candidate(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK\x03\x04")
        && Archive::open(bytes).is_ok_and(|zip| zip.names().any(|n| n == "AndroidManifest.xml"))
}

/// Desktop operations permitted on one reviewed, immutable snapshot.
/// None of these operations are accessible to Android bytecode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    /// Store the user-confirmed APK under its canonical ID.
    Install,
    /// Replace a verified installed version after explicit review of an upgrade.
    Update,
    /// Check the on-disk copy before launch or removal.
    Check,
    /// Delete the explicitly confirmed, unchanged installation.
    Remove,
}

/// Failure during bounded input parsing or isolated execution.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// The selected user file or directory is unavailable.
    Storage,
    /// A previously reviewed file changed, or an installation already exists.
    Changed,
    /// The file exceeds a documented limit.
    Limit,
    /// Invalid or unsupported ZIP layout, entry name, flags or method.
    Archive,
    /// Invalid stream or file integrity checksum.
    Integrity,
    /// Missing or malformed binary Android manifest.
    Manifest,
    /// Invalid or unsupported Android string or layout resource.
    Resources,
    /// No supported MAIN and LAUNCHER activity.
    Launcher,
    /// Missing, non-contiguous or excessive DEX files, or a duplicated class.
    Multidex,
    /// The APK includes native shared libraries.
    Native,
    /// Malformed or inconsistent DEX or instruction.
    Dex,
    /// Unsupported Dalvik version or class features.
    Version,
    /// Unsupported Android framework class, method or service.
    Framework,
    /// A named Android component has no supported receiver in this profile.
    TargetUnavailable,
    /// Unimplemented Dalvik instruction.
    Opcode,
    /// No supported v2 signer was present.
    SignerUnsupported,
    /// The signed contents, certificate or signature did not match.
    SignerInvalid,
    /// The update did not have the same verified certificate as the installed app.
    SignerChanged,
    /// An update requires a strictly newer Android version code.
    VersionNotNewer,
    /// A type, view hierarchy or state was invalid during execution.
    State,
    /// A step, memory or invocation budget was exhausted.
    Budget,
}

impl From<orbita_zip::Error> for Error {
    fn from(value: orbita_zip::Error) -> Self {
        match value {
            orbita_zip::Error::Archive => Self::Archive,
            orbita_zip::Error::Integrity => Self::Integrity,
            orbita_zip::Error::Limit => Self::Limit,
        }
    }
}

impl Error {
    /// A short, static diagnostic for a review sheet or shell.
    pub fn describe(self, russian: bool) -> &'static str {
        let (ru, en) = match self {
            Self::Storage => (
                "Файл недоступен в домашней папке",
                "File unavailable in this home",
            ),
            Self::Changed => (
                "Пакет уже установлен или изменён",
                "Package already installed or changed",
            ),
            Self::Limit => (
                "Превышен лимит размера APK или ресурса",
                "APK or resource exceeds a size limit",
            ),
            Self::SignerUnsupported => (
                "Требуется поддерживаемая подпись APK v2",
                "Supported APK v2 signature required",
            ),
            Self::SignerInvalid => ("Подпись APK не совпадает", "APK signature invalid"),
            Self::SignerChanged => (
                "Другой сертификат приложения",
                "Different signing certificate",
            ),
            Self::VersionNotNewer => (
                "Уже установлена эта или более новая версия",
                "Same or newer version installed",
            ),
            Self::Archive => ("Неподдерживаемый архив APK", "Unsupported APK archive"),
            Self::Integrity => ("Не совпала контрольная сумма", "Integrity check failed"),
            Self::Manifest => (
                "Проверьте AndroidManifest.xml",
                "Invalid AndroidManifest.xml",
            ),
            Self::Resources => (
                "Неподдерживаемый ресурс или макет Android",
                "Invalid or unsupported Android resource or layout",
            ),
            Self::Launcher => (
                "Нет доступной Activity для запуска",
                "No launchable Activity",
            ),
            Self::Multidex => (
                "Нарушен порядок, лимит DEX или повторяются классы",
                "Missing, extra or conflicting DEX files",
            ),
            Self::Native => (
                "Нужны нативные библиотеки Android",
                "Native Android libraries required",
            ),
            Self::Dex => ("Некорректный файл DEX", "Malformed DEX"),
            Self::Version => ("Неподдерживаемый профиль DEX", "Unsupported DEX profile"),
            Self::TargetUnavailable => (
                "Приложение для передачи недоступно",
                "Requested receiving app unavailable",
            ),
            Self::Framework => (
                "Требуется дополнительный API Android",
                "Additional Android API required",
            ),
            Self::Opcode => (
                "Команда Dalvik не поддерживается",
                "Unsupported Dalvik instruction",
            ),
            Self::State => (
                "Activity вернула недопустимое состояние",
                "Invalid Activity state",
            ),
            Self::Budget => ("Превышен лимит выполнения", "Execution budget exhausted"),
        };
        if russian { ru } else { en }
    }
}

type Result<T> = core::result::Result<T, Error>;

/// Exact Java package syntax accepted as a single safe OrbitaFS basename.
/// OrbitaFS reserves 56 bytes per component, including the ".apk" suffix.
pub fn valid_id(id: &str) -> bool {
    id.len() <= 52 && id.contains('.') && id.split('.').all(segment)
}

/// Whether our Android resource profile understands this language tag,
/// such as 'en', 'fil', 'de-DE' or 'sr-Latn-RS'. This checks syntax, not translation coverage.
pub fn supported_language(tag: &str) -> bool {
    resources::supported_tag(tag)
}

/// Return the canonical per-user installation path for a validated package.
pub fn installed_path(id: &str) -> Option<String> {
    valid_id(id).then(|| format!("{DIRECTORY}/{id}.apk"))
}

/// Literal APK path in the current user's home, before inode-level validation.
pub fn user_apk(path: &str) -> bool {
    path.starts_with("/home/user/")
        && path
            .rsplit_once('.')
            .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("apk"))
        && xml::visible(path, 1024)
        && path.split('/').count() <= 22
        && path[1..]
            .split('/')
            .all(|segment| !matches!(segment, "" | "." | ".."))
}

fn segment(s: &str) -> bool {
    s.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

/// Untrusted, bounded manifest data. No permissions are granted. Reading
/// this metadata never executes bytecode or verifies a publisher identity.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Info {
    /// Manifest package identifier.
    pub id: String,
    /// Literal or localized string label. The package ID is the fallback.
    pub label: String,
    /// Version name when present as a literal.
    pub version: String,
    /// Manifest versionCode.
    pub version_code: u32,
    /// Upper 32 bits of the Android version code, defaulting to zero.
    pub version_code_major: u32,
    /// Requested minimum Android API level.
    pub min_sdk: Option<u32>,
    /// Requested target Android API level.
    pub target_sdk: Option<u32>,
    /// Qualified main activity class with the LAUNCHER category.
    pub launcher: Option<String>,
    /// Explicitly exported, unprotected SEND receiver for plain text only.
    /// This is a share target, not authorization to run on boot or launch.
    pub text_receiver: Option<String>,
    /// Exact exported VIEW callback URI for the launcher, when present.
    /// This metadata alone never authorizes a browser handoff.
    pub browser_callback: Option<String>,
    /// Enabled, exported alias selecting the launcher class, if any.
    /// Only the resolved, previously declared real class enters DEX.
    pub launcher_alias: Option<String>,
    /// Enabled Activity classes in the same manifest. Non-exported classes
    /// can be reached only by explicit intents within the originating APK.
    pub activities: Vec<String>,
    /// Android configChanges masks in the same order as enabled activities.
    /// A missing or unresolved declaration does not grant callback delivery.
    pub activity_changes: Vec<u32>,
    /// Explicit screenOrientation constants, in enabled Activity order.
    /// Missing or unknown values use the system orientation policy.
    pub activity_orientations: Vec<Option<u32>>,
    /// Explicit or inherited android:theme, indexed with real activities.
    /// This changes application content only, never trusted system chrome.
    pub activity_themes: Vec<Option<u32>>,
    /// Declarative manifest requirements outside the Activity runtime.
    /// Each component kind comes from a fixed allowlist of framework names.
    pub components: Vec<(&'static str, String)>,
    /// One eligible process-private provider (class, authority). This is
    /// declarative metadata. It never grants a URI, IPC or filesystem access.
    pub private_provider: Option<(String, String)>,
    /// Optional app icon resource referenced by the launcher or application.
    /// Only local static PNG entries are eligible for menu presentation.
    pub icon: Option<u32>,
    /// Untrusted raster from this APK’s own launcher resource, only populated
    /// by [Info::preview]. The UI validates and decodes it once per card.
    pub preview_png: Option<Vec<u8>>,
    /// Requested permission identifiers. These are informational only.
    pub permissions: Vec<String>,
    /// Number of root classes*.dex entries.
    pub dex_files: usize,
    /// Names of native ABI directories in the archive.
    pub abis: Vec<String>,
    /// A nonstandard Application subclass needs an Android lifecycle.
    pub custom_application: bool,
    /// Bounded, unverified headers and known profile limits. Display only.
    /// The launcher never relies on these rows to make trust decisions.
    pub diagnostics: Vec<Diagnostic>,
}

impl Info {
    /// Activity selected by this profile's manifest rules. A plain-text
    /// SEND receiver can be the only entry, without a home-screen launcher.
    /// This does not check the code or authorize execution.
    pub fn entry_activity(&self) -> Option<&str> {
        self.launcher.as_deref().or(self.text_receiver.as_deref())
    }

    /// The selected entry if it has an eligible plain-text SEND filter.
    /// A receiver on another Activity is outside the single-entry profile.
    /// Actual dispatch still requires package checks and user approval.
    pub fn text_entry(&self) -> Option<&str> {
        self.entry_activity()
            .filter(|&class| self.text_receiver.as_deref() == Some(class))
    }

    /// Version used for update ordering. The displayed version name has
    /// no authority to override the numeric Android version.
    pub fn long_version_code(&self) -> u64 {
        (u64::from(self.version_code_major) << 32) | u64::from(self.version_code)
    }

    /// Read an isolated binary AndroidManifest.xml, as emitted by AAPT2.
    /// This never inspects an APK or exposes a handle for installation.
    /// Icons and translated labels requiring resources.arsc are unresolved.
    pub fn manifest(data: &[u8]) -> Result<Self> {
        if data.len() > 256 * 1024 {
            return Err(Error::Limit);
        }
        manifest::read(data).map(|(info, _)| info)
    }

    /// Parse only the binary manifest of a stable APK version by range.
    ///
    /// The callback receives an absolute byte offset and a buffer of at
    /// most 64 KiB. Return its exact byte count, or None on error. The
    /// ZIP catalog and manifest CRC are checked. Resources, DEX, native
    /// libraries and signatures are not examined. This grants no authority
    /// to install a package or run its code.
    pub fn manifest_at(
        size: usize,
        mut read: impl FnMut(usize, &mut [u8]) -> Option<usize>,
    ) -> Result<Self> {
        let mut failed = false;
        let raw = orbita_zip::android_manifest_at(size, |offset, out| {
            let count = read(offset, out);
            failed |= count != Some(out.len());
            count
        });
        if failed {
            return Err(Error::Storage);
        }
        Self::manifest(&raw?.ok_or(Error::Manifest)?)
    }

    /// Read-only range report of the manifest and DEX and ABI entry names.
    /// Requires a file that stays unchanged throughout the operation.
    /// No code, signer, resources or other payloads are inspected. The
    /// result conveys no authority to install or run a package.
    pub fn manifest_report_at(
        size: usize,
        read: impl FnMut(usize, &mut [u8]) -> Option<usize>,
    ) -> Result<Self> {
        Self::report_layout_at(size, read).map(|(info, _)| info)
    }

    fn report_layout_at(
        size: usize,
        read: impl FnMut(usize, &mut [u8]) -> Option<usize>,
    ) -> Result<(Self, orbita_zip::Layout)> {
        Self::read_layout(size, read, false)
    }

    fn read_layout(
        size: usize,
        mut read: impl FnMut(usize, &mut [u8]) -> Option<usize>,
        sectors: bool,
    ) -> Result<(Self, orbita_zip::Layout)> {
        let mut failed = false;
        let range = |offset: usize, out: &mut [u8]| {
            let count = read(offset, out);
            failed |= count != Some(out.len());
            count
        };
        let report = |raw: &[u8], names: &mut dyn Iterator<Item = &str>| {
            Self::entries(raw, names).map(|(info, _)| info)
        };
        let result = match sectors {
            #[cfg(feature = "startup-probe-usb")]
            true => orbita_zip::android_manifest_sector_layout_at(size, range, report),
            _ => orbita_zip::android_manifest_layout_at(size, range, report),
        };
        if failed {
            return Err(Error::Storage);
        }
        let (info, layout) = result?.ok_or(Error::Manifest)?;
        Ok((info?, layout))
    }

    /// Inspect the local directory, AndroidManifest.xml and bounded headers.
    /// No package snapshot, signature trust or execution handle is produced.
    pub fn metadata(bytes: &[u8]) -> Result<Self> {
        Self::read_metadata(bytes, false)
    }

    /// Read the same non-executable metadata, optionally resolving a default
    /// label and raster launcher icon. Display data confers no authority.
    pub fn preview(bytes: &[u8]) -> Result<Self> {
        Self::read_metadata(bytes, true)
    }

    fn read_metadata(bytes: &[u8], visuals: bool) -> Result<Self> {
        let index = orbita_zip::Index::open(bytes)?;
        Self::from_index(&index, visuals)
    }

    // Free the manifest buffer before looking up a large table or an icon.
    // Host lifecycle analysis needs these facts, but no header previews.
    fn indexed_manifest(index: &orbita_zip::Index<'_>) -> Result<(Self, Option<u32>)> {
        let raw = index
            .metadata("AndroidManifest.xml")?
            .ok_or(Error::Manifest)?;
        Self::entries(&raw, index.names())
    }

    fn from_index(index: &orbita_zip::Index<'_>, visuals: bool) -> Result<Self> {
        let (mut info, label) = Self::indexed_manifest(index)?;
        if visuals && (label.is_some() || info.icon.is_some()) {
            // A malformed optional table must not hide the manifest or
            // change the executable-package validation path.
            let _ = resources::preview(index, &mut info, label);
        }
        info.diagnostics = headers::inspect(&info, index.names(), |name| index.header(name));
        Ok(info)
    }

    /// Read bounded metadata and, when referenced, a default label resource.
    pub fn inspect(bytes: &[u8]) -> Result<Self> {
        Self::inspect_language(bytes, "")
    }

    /// As inspect, choosing a label from this archive for the given language
    /// or language-region pair. Unsupported tags fall back to the default.
    pub fn inspect_language(bytes: &[u8], language: &str) -> Result<Self> {
        let zip = Archive::open(bytes)?;
        let (mut info, label) = Self::read(&zip)?;
        if let Some(id) = label
            && let Ok(mut res) = resources::Resources::read(&zip, &info.id)
        {
            res.select_language(language);
            info.resolve_label(id, &res);
        }
        info.diagnostics = headers::inspect(&info, zip.names(), |name| zip.header(name));
        Ok(info)
    }

    fn resolve_label(&mut self, id: u32, res: &resources::Resources) {
        if let Ok(label) = res.reference(id).and_then(|index| res.text(index))
            && xml::visible(label, 96)
        {
            self.label = String::from(label);
        } else {
            self.label.clone_from(&self.id);
        }
    }

    fn read(zip: &Archive<'_>) -> Result<(Self, Option<u32>)> {
        let raw = zip
            .extract_cow("AndroidManifest.xml", 256 * 1024)?
            .ok_or(Error::Manifest)?;
        Self::entries(&raw, zip.names())
    }

    fn entries<'a>(
        raw: &[u8],
        names: impl Iterator<Item = &'a str>,
    ) -> Result<(Self, Option<u32>)> {
        let (mut info, label) = manifest::read(raw)?;
        for name in names {
            if headers::is_dex(name) {
                info.dex_files += 1;
            }
            if let Some(abi) = headers::library_abi(name)
                && !info.abis.iter().any(|s| s == abi)
            {
                if info.abis.len() >= 16
                    || abi.len() > 32
                    || !abi
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                {
                    return Err(Error::Limit);
                }
                info.abis.push(String::from(abi));
            }
        }
        Ok((info, label))
    }

    fn dex_names(&self, zip: &Archive<'_>) -> Result<&'static [&'static str]> {
        // A package cannot hide code behind a non-canonical number, a gap
        // or an extra executable past the first missing part.
        let names = DEX_NAMES.get(..self.dex_files).ok_or(Error::Multidex)?;
        if names.is_empty() || !names.iter().all(|&name| zip.names().any(|n| n == name)) {
            return Err(Error::Multidex);
        }
        Ok(names)
    }

    fn load(&mut self, zip: &Archive<'_>) -> Result<dex::Program> {
        // Keep only this review's successfully extracted members until their
        // diagnostic rows are complete, even on a later DEX or linker error.
        let mut files = Vec::new();
        let program = self.read_program(zip, &mut files);
        self.diagnostics = headers::inspect_with_dex(self, zip.names(), &files, |n| zip.header(n));
        program
    }

    fn read_program<'a>(
        &self,
        zip: &Archive<'a>,
        files: &mut Vec<Cow<'a, [u8]>>,
    ) -> Result<dex::Program> {
        if !self.abis.is_empty() {
            return Err(Error::Native);
        }
        let names = self.dex_names(zip)?;
        if !valid_id(&self.id) {
            return Err(Error::Framework);
        }
        let class = self.entry_activity().ok_or(Error::Launcher)?;
        let mut remaining = DEX_LIMIT;
        files
            .try_reserve_exact(names.len())
            .map_err(|_| Error::Limit)?;
        for &name in names {
            let bytes = zip.extract_cow(name, remaining)?.ok_or(Error::Multidex)?;
            remaining -= bytes.len();
            files.push(bytes);
        }
        // Providers may run even before Application.onCreate. A manifest
        // declaring one cannot silently start without its initialization.
        let mut providers = self
            .components
            .iter()
            .filter(|(kind, _)| *kind == "Provider");
        let provider = match (providers.next(), providers.next(), &self.private_provider) {
            (None, None, None) => None,
            (Some((_, owner)), None, Some((checked, _))) if owner == checked => {
                Some(owner.as_str())
            }
            _ => return Err(Error::Framework),
        };
        let mut program = dex::Program::parse_manifest(
            files,
            class,
            &self.activities,
            &self.activity_changes,
            &self.id,
            dex::Startup {
                application: self
                    .components
                    .iter()
                    .find(|(kind, _)| *kind == "Application")
                    .map(|(_, name)| name.as_str()),
                factory: self
                    .components
                    .iter()
                    .find(|(kind, _)| *kind == "AppComponentFactory")
                    .map(|(_, name)| name.as_str()),
                provider,
            },
        )?;
        if let Some(provider) = &mut program.provider
            && provider.attach.is_some()
        {
            // Sole source of ProviderInfo. The manifest reader has already
            // admitted this one private authority in the package namespace.
            let (owner, authority) = self.private_provider.as_ref().ok_or(Error::Framework)?;
            if owner != &provider.name {
                return Err(Error::Framework);
            }
            provider.authority = Some(authority.clone());
        }
        for screen in program.screens.values_mut() {
            screen.orientation = screen.manifest_slot
                .and_then(|i| self.activity_orientations.get(i).copied().flatten());
        }
        program.browser_callback = self.browser_callback.clone();
        program.target_before_28 = self.target_sdk.or(self.min_sdk).unwrap_or(1) < 28;
        program.vibration_declared = self
            .permissions
            .iter()
            .any(|p| p == activity::haptics::PERMISSION);
        program.install_declared = self
            .permissions
            .iter()
            .any(|p| p == "android.permission.REQUEST_INSTALL_PACKAGES");
        program.network_access = self
            .permissions
            .iter()
            .any(|p| p == activity::network::PERMISSION);
        program.notices_declared = self
            .permissions
            .iter()
            .any(|p| p == activity::notifications::PERMISSION);
        program.camera_declared = self
            .permissions
            .iter()
            .any(|p| p == "android.permission.CAMERA");
        if program.requires_internet
            && !self
                .permissions
                .iter()
                .any(|s| s == "android.permission.INTERNET")
        {
            return Err(Error::Framework);
        }
        Ok(program)
    }
}

/// Menu metadata. This value has no program, paths, or execution capability.
pub struct Shortcut {
    /// Exact package name, checked against the installation.
    pub id: String,
    /// Public version from the same manifest as the label.
    pub version: String,
    /// Public version code from that manifest.
    pub version_code: u32,
    /// True only for a launcherless ACTION_SEND receiver. The shell must
    /// never turn this entry into a home-screen launch action.
    pub text_receiver: bool,
    /// A declared text receiver, either share-only or the launcher itself.
    pub accepts_text: bool,
    /// Localized title from the reviewed APK. It is untrusted plain text.
    pub label: String,
    /// Optional complete PNG file. Always decode with dimensional limits.
    pub png: Option<Vec<u8>>,
    /// Bounded path-only SVG generated from a verified VectorDrawable schema.
    /// This is untrusted display data, mutually exclusive with the PNG.
    pub vector_icon: Option<Vec<u8>>,
    /// For adaptive icons only, the opaque ARGB color behind the PNG layer.
    pub icon_background: Option<u32>,
}

impl Shortcut {
    /// Resolve a single installed shortcut without reading or executing DEX.
    /// The manifest must match the installation selected by the profile.
    pub fn inspect(bytes: &[u8], id: &str, language: &str) -> Result<Self> {
        let result = Self::entry(bytes, id, language)?;
        if result.text_receiver {
            return Err(Error::Changed);
        }
        Ok(result)
    }

    fn entry(bytes: &[u8], id: &str, language: &str) -> Result<Self> {
        let archive = Archive::open(bytes)?;
        let (mut info, label) = Info::read(&archive)?;
        if !valid_id(id)
            || id != info.id
            || info.entry_activity().is_none()
            || info.dex_names(&archive).is_err()
            || !info.abis.is_empty()
        {
            return Err(Error::Changed);
        }
        let mut artwork = None;
        if (info.icon.is_some() || label.is_some())
            && let Ok((mut strings, image)) =
                resources::Resources::shortcut(&archive, id, info.icon)
        {
            strings.select_language(language);
            if let Some(id) = label {
                info.resolve_label(id, &strings);
            }
            artwork = image;
        }
        let (png, vector_icon, icon_background) = match artwork {
            Some(resources::IconFile::Raster { png, background }) => (Some(png), None, background),
            Some(resources::IconFile::Vector(data)) => (None, Some(data), None),
            None => (None, None, None),
        };
        Ok(Self {
            accepts_text: info.text_entry().is_some(),
            id: info.id,
            version: info.version,
            version_code: info.version_code,
            label: info.label,
            text_receiver: info.launcher.is_none(),
            icon_background,
            png,
            vector_icon,
        })
    }
}

/// A validated snapshot for one human review. The immutable archive, parsed
/// metadata and program cannot become mismatched when a source file changes.
pub struct Package {
    bytes: Arc<Vec<u8>>,
    signature: Signature,
    previous: Option<Previous>,
    info: Info,
    label: Option<u32>,
    artwork: Option<resources::IconFile>,
    program: Result<dex::Program>,
    #[cfg(feature = "storage")]
    fingerprint: Option<[u8; 32]>,
}

struct Previous {
    version: u64,
    #[cfg(feature = "storage")]
    bytes: Arc<Vec<u8>>,
    #[cfg(feature = "storage")]
    fingerprint: Option<[u8; 32]>,
}

impl Package {
    /// Parse the archive and check supported instructions, without calling
    /// constructors, activities, event handlers or framework APIs.
    pub fn inspect(bytes: Vec<u8>) -> Result<Self> {
        Self::inspect_snapshot(Arc::new(bytes))
    }

    /// Inspect the same immutable bytes across attempts to queue a worker.
    pub fn inspect_snapshot(bytes: Arc<Vec<u8>>) -> Result<Self> {
        let (zip, layout) = Archive::open_with_layout(&bytes)?;
        let signature = signature::verify(&bytes, layout);
        let (mut info, label) = Info::read(&zip)?;
        let (resources, artwork) = match resources::Resources::read_with_icon(&zip, &info.id, info.icon)
        {
            Ok((res, image)) => (Ok(res), image),
            Err(error) => (Err(error), None),
        };
        if let (Some(id), Ok(res)) = (label, &resources) {
            info.resolve_label(id, res);
        }
        let program = info.load(&zip).and_then(|mut p| {
            p.resources = resources?;
            p.resources.bind_themes(&info.activity_themes);
            if let Some(fragment) = p.fragment
                && let Some(id) = fragment.settings_xml(&p)?
            {
                p.resources.load_settings(&zip, id, &info.id)?;
            }
            if p.reads_catalog || p.reads_owner {
                p.catalog.push(VisiblePackage::from_info(&info)?);
            }
            Ok(p)
        });
        #[cfg(feature = "storage")]
        let fingerprint = program.as_ref().ok().filter(|p| p.persistent).map(|_| {
            use sha2::{Digest, Sha256};
            Sha256::digest(bytes.as_slice()).into()
        });
        Ok(Self {
            #[cfg(feature = "storage")]
            fingerprint,
            bytes,
            signature,
            previous: None,
            info,
            label,
            artwork,
            program,
        })
    }

    /// Bind a supported Activity and its review to a locale from this APK.
    /// Prefer the region, then the base language and finally default values.
    /// No archive or external files are read and no DEX is run here.
    pub fn with_language(mut self, language: &str) -> Self {
        if let Ok(program) = &mut self.program {
            program.resources.select_language(language);
            if let Some(id) = self.label {
                self.info.resolve_label(id, &program.resources);
                if let Some(owner) = program.catalog.first_mut() {
                    match VisiblePackage::from_info(&self.info) {
                        Ok(info) => *owner = info,
                        Err(error) => self.program = Err(error),
                    }
                }
            }
        }
        self
    }

    /// Metadata read from this candidate's manifest and ZIP directory.
    pub fn info(&self) -> &Info {
        &self.info
    }

    /// Optional untrusted icon PNG from the same archive, at most 160 KiB.
    /// The UI must check decoded dimensions separately and retain its own
    /// native warning, action buttons, and application identity.
    pub fn icon(&self) -> Option<&[u8]> {
        match &self.artwork {
            Some(resources::IconFile::Raster { png, .. }) => Some(png),
            _ => None,
        }
    }

    /// A path-only SVG generated from Android binary XML. Callers must
    /// bound output dimensions and never load referenced resources.
    pub fn vector_icon(&self) -> Option<&[u8]> {
        match &self.artwork {
            Some(resources::IconFile::Vector(data)) => Some(data),
            _ => None,
        }
    }

    /// Opaque ARGB underlay for an Android adaptive foreground. Absence
    /// means the PNG is a complete traditional raster icon.
    pub fn icon_background(&self) -> Option<u32> {
        match &self.artwork {
            Some(resources::IconFile::Raster { background, .. }) => *background,
            _ => None,
        }
    }

    /// Android v2 signing identity verified on the exact reviewed bytes.
    /// This is not a statement about the safety or origin of the publisher.
    pub fn signature(&self) -> Signature {
        self.signature
    }

    /// Size of this precise snapshot.
    pub fn size(&self) -> usize {
        self.bytes.len()
    }

    /// Static compatibility check. Execution can still fail on invalid
    /// state, an unsupported runtime value or a resource limit.
    pub fn compatible(&self) -> Result<()> {
        self.program.as_ref().map(|_| ()).map_err(|e| *e)
    }

    fn signer(&self) -> Result<[u8; 32]> {
        match self.signature {
            Signature::V2(cert) => Ok(cert),
            Signature::Invalid => Err(Error::SignerInvalid),
            Signature::NoV2 | Signature::Unsupported | Signature::RsaSize(_) => {
                Err(Error::SignerUnsupported)
            }
        }
    }

    /// Require both runtime compatibility and a verified v2 certificate.
    pub fn installable(&self) -> Result<()> {
        self.compatible()?;
        if self.share_only() && self.uses_preferences() {
            return Err(Error::Framework);
        }
        self.signer().map(|_| ())
    }

    /// Inflate this signed APK's localized menu. The returned model owns
    /// only its visibility flags. This does not call any DEX callbacks.
    pub fn options_menu(&self, resource: u32) -> Result<OptionsMenu<'_>> {
        self.installable()?;
        self.program
            .as_ref()
            .map_err(|e| *e)?
            .resources
            .options_menu(resource)
    }

    /// Inflate a private, in-memory settings draft. No DEX callback,
    /// preference write, external activity or settings change runs here.
    pub fn preference_screen(
        &self,
        resource: u32,
        prefs: &Preferences,
    ) -> Result<PreferenceScreen<'_>> {
        self.check_profile(prefs)?;
        let program = self.program.as_ref().map_err(|e| *e)?;
        let zip = Archive::open(&self.bytes)?;
        program
            .resources
            .preference_screen(&zip, resource, &self.info.id, prefs)
    }

    /// Bind a proposed upgrade to a specific, signed installed snapshot.
    /// Use the immutable installation returned by the profile's snapshot
    /// operation. Calling this method alone does not change any files.
    pub fn prepare_update(&mut self, installed: Package) -> Result<()> {
        self.previous = None;
        self.installable()?;
        if installed.info.id != self.info.id {
            return Err(Error::Changed);
        }
        if installed.signer()? != self.signer()? {
            return Err(Error::SignerChanged);
        }
        let version = installed.info.long_version_code();
        if version >= self.info.long_version_code() {
            return Err(Error::VersionNotNewer);
        }
        self.previous = Some(Previous {
            version,
            #[cfg(feature = "storage")]
            bytes: installed.bytes,
            #[cfg(feature = "storage")]
            fingerprint: installed.fingerprint,
        });
        Ok(())
    }

    /// Numeric version of the verified package this review would replace.
    pub fn update_from(&self) -> Option<u64> {
        self.previous.as_ref().map(|old| old.version)
    }

    /// Release the old APK snapshot after committing this replacement.
    pub fn finish_update(&mut self) {
        self.previous = None;
    }

    /// An APK with no launcher can expose a short-lived SEND activity.
    /// It can only be invoked with explicitly supplied plain text.
    pub fn share_only(&self) -> bool {
        self.info.launcher.is_none() && self.info.text_receiver.is_some()
    }

    /// The source application and package card must both ask the user.
    /// SEND never gains access to private preferences or installed-app lists.
    pub fn accepts_text(&self) -> bool {
        self.info.text_entry().is_some()
            && self
                .program
                .as_ref()
                .is_ok_and(|p| !p.persistent && !p.reads_catalog)
    }

    /// Open an interactive receiver using only the supplied plain text.
    /// A share-only receiver must instead complete via [Self::send_text].
    pub fn launch_text(self, text: &str) -> Result<Activity> {
        self.installable()?;
        if self.share_only() || !self.accepts_text() {
            return Err(Error::Framework);
        }
        Activity::receive_text(self.program?, text)
    }

    /// Predicate for the shell's one-line SEND editor. The runtime also
    /// rejects an empty submission even though it is a valid edit state.
    pub fn accepts_share_edit(text: &str) -> bool {
        activity::preferences::plain(text)
    }

    /// Deliver one user-confirmed text value to a share-only Activity.
    /// The result is app-local plain text and cannot modify a system service.
    pub fn send_text(&self, text: &str) -> Result<TextReply> {
        self.installable()?;
        if !self.share_only() || self.uses_preferences() {
            return Err(Error::Framework);
        }
        Activity::send_text(self.program.as_ref().map_err(|e| *e)?, text)
    }

    /// Start the optional Application, then the launcher Activity, only
    /// after the user explicitly chooses to run the checked package.
    pub fn launch(self) -> Result<Activity> {
        self.launch_with(Preferences::default())
    }

    /// Whether verified DEX references preferences or private files. No data is
    /// loaded automatically by reviewing, copying or installing an APK.
    pub fn uses_preferences(&self) -> bool {
        self.program
            .as_ref()
            .is_ok_and(|program| program.persistent)
    }

    fn check_profile(&self, _prefs: &Preferences) -> Result<()> {
        self.installable()?;
        if self.share_only() {
            return Err(Error::Launcher);
        }
        #[cfg(feature = "storage")]
        if let Some(bound) = &_prefs.binding
            && !bound.matches(self)
        {
            return Err(Error::Changed);
        }
        Ok(())
    }

    /// Start with the owning profile's private preferences. A populated
    /// snapshot from another APK cannot be supplied to this application.
    pub fn launch_with(self, prefs: Preferences) -> Result<Activity> {
        let program = self.bind_program(&prefs)?;
        Activity::new(program, prefs)
    }

    // Read-only admission. Tests can exercise the exact binding and services
    // independently without executing an APK on the build machine.
    fn bind_program(self, prefs: &Preferences) -> Result<dex::Program> {
        self.check_profile(prefs)?;
        let program = self.program?;
        #[cfg(feature = "storage")]
        let program = {
            let mut program = program;
            if program.reads_source {
                let bound = prefs.binding.as_ref().ok_or(Error::Storage)?;
                program.source = Some(bound.open_source()?);
            }
            program
        };
        #[cfg(not(feature = "storage"))]
        if program.reads_source {
            return Err(Error::Storage);
        }
        Ok(program)
    }
}

/// Result returned by an explicitly invoked text receiver. Both strings
/// are supplied by the untrusted program and belong to this invocation.
pub struct TextReply {
    /// Optional message created by the application.
    pub message: Option<Toast>,
    /// Plain text written to the application's private clipboard.
    /// Only the user can decide whether to export it to another app.
    pub text: Option<String>,
}

#[cfg(test)]
mod tests;
