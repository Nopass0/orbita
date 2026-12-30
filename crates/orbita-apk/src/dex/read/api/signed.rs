//! Inspect the primary DEX only after authenticating all APK bytes. A
//! report holds no reader, DEX, compiled program or launch capability.
use super::*;
use crate::{Info, SignatureError, SignedReads, VerifiedSignature};
use core::mem::size_of;

/// Manifest entry or one of its local parents in the primary DEX.
#[derive(Debug)]
pub struct StartupClass {
    /// Fixed role of the manifest class, also used for its immediate parents.
    pub role: &'static str,
    /// Full class descriptor. Names are untrusted input even after v2 checks.
    pub owner: String,
    /// Whether this class was found in classes.dex. No other DEX is searched.
    pub present: bool,
    /// Declared parent if the class is present and has a superclass.
    pub parent: Option<String>,
    /// The exact four-unit constructor calls its declared parent with the
    /// original receiver and returns. This does not link or verify the callee.
    pub direct_constructor: bool,
    /// Selected startup declarations and checked instruction spans. Other
    /// than direct constructors, bodies are not decoded by this report.
    pub methods: Vec<DexMethod>,
}

/// Read-only diagnostic for a verified APK and just its primary DEX.
/// It never admits or runs the package and cannot skip secondary DEX
/// validation, dependencies, permissions or limits at installation.
#[derive(Debug)]
pub struct SignedStartup {
    /// Byte length covered by the whole-file hash.
    pub size: usize,
    /// Android v2 signer and file hashes. These do not establish a publisher.
    pub verified: VerifiedSignature,
    /// Transfers and temporary page storage. The cache is already released.
    pub reads: SignedReads,
    /// Untrusted package identifier from the authenticated manifest.
    pub package: String,
    /// Exact major and minor version code from the authenticated manifest.
    pub version_code: u64,
    /// Root DEX names validated in the ZIP. Only classes.dex was decoded.
    pub files: usize,
    /// Size of the decoded primary DEX, already released.
    pub dex_bytes: usize,
    /// Temporary heap capacity of the primary DEX array.
    pub dex_capacity: usize,
    /// Temporary primary DEX class directory capacity in bytes.
    pub directory_bytes: usize,
    /// Number of distinct class definitions in the primary DEX.
    pub classes: usize,
    /// Selected manifest roles and local parents, not execution order.
    pub entries: Vec<StartupClass>,
}

type Report<T> = core::result::Result<T, SignatureError>;

impl SignedStartup {
    /// Read a stable, seekable APK. Each request must return the exact count
    /// (at most 64 KiB). Verify the entire Android v2 content and then
    /// compare each page needed for selection with its original digest.
    /// A changed, short or unavailable source cannot yield a partial report.
    pub fn read_at(
        size: usize,
        read: impl FnMut(usize, &mut [u8]) -> Option<usize>,
    ) -> Report<Self> {
        Self::inspect(size, read).map(|(report, _)| report)
    }

    pub(super) fn inspect(
        size: usize,
        read: impl FnMut(usize, &mut [u8]) -> Option<usize>,
    ) -> Report<(Self, DexIndex<'static>)> {
        let (verified, reads, primary) = crate::signature::primary(size, read)?;
        let info = Info::manifest(&primary.manifest)?;
        drop(primary.manifest);
        let mut dex = Some(primary.dex);
        let index = DexIndex::build(1, DEX_BYTES, |_, _| Ok(Cow::Owned(dex.take().ok_or(Bad)?)))?;
        Self::from_primary(size, verified, reads, info, primary.files, index)
    }

    pub(super) fn from_primary(
        size: usize,
        verified: VerifiedSignature,
        reads: SignedReads,
        info: Info,
        files: usize,
        index: DexIndex<'static>,
    ) -> Report<(Self, DexIndex<'static>)> {
        let [Cow::Owned(dex)] = index.parts.as_slice() else {
            return Err(Bad.into());
        };
        let dex_capacity = dex.capacity();
        let mut report = Self {
            size,
            verified,
            reads,
            package: info.id.clone(),
            version_code: info.long_version_code(),
            files,
            dex_bytes: index.dex_bytes(),
            dex_capacity,
            directory_bytes: index.directory_bytes(),
            classes: index.classes(),
            entries: Vec::new(),
        };
        for role in ["AppComponentFactory", "Application"] {
            if let Some((_, name)) = info.components.iter().find(|(kind, _)| *kind == role) {
                report.inspect_role(&index, role, name)?;
            }
        }
        if let Some((name, _)) = &info.private_provider {
            report.inspect_role(&index, "Provider", name)?;
        }
        if let Some(name) = info.entry_activity() {
            report.inspect_role(&index, "Activity", name)?;
        }
        Ok((report, index))
    }

    fn inspect_role(&mut self, index: &DexIndex<'_>, role: &'static str, name: &str) -> Result<()> {
        let mut owner = format!("L{};", name.replace('.', "/"));
        for _ in 0..=inheritance::MAX_BASES {
            let Some(class) = index.class(&owner)? else {
                self.entries.push(StartupClass {
                    role,
                    owner,
                    present: false,
                    parent: None,
                    direct_constructor: false,
                    methods: Vec::new(),
                });
                break;
            };
            let direct_constructor = direct(&class, &index.parts[0])?;
            let mut methods = Vec::new();
            for method in class.methods {
                if selected(role, &method) {
                    methods.push(method);
                }
            }
            let next = class
                .parent
                .as_ref()
                .filter(|p| inheritance::valid_base(p))
                .cloned();
            self.entries.push(StartupClass {
                role,
                owner,
                present: true,
                parent: class.parent,
                direct_constructor,
                methods,
            });
            let Some(parent) = next else { break };
            owner = parent;
        }
        Ok(())
    }

    /// Capacity in bytes of data owned by the returned report, including
    /// its inline fields and vectors. Allocator overhead is excluded.
    pub fn retained_bytes(&self) -> usize {
        let mut bytes = size_of::<Self>()
            + self.package.capacity()
            + self.entries.capacity() * size_of::<StartupClass>();
        for e in &self.entries {
            bytes += e.owner.capacity()
                + e.parent.as_ref().map_or(0, String::capacity)
                + e.methods.capacity() * size_of::<DexMethod>();
            for m in &e.methods {
                bytes += m.name.capacity() + m.signature.capacity()
            }
        }
        bytes
    }
}

pub(super) fn selected(role: &str, method: &DexMethod) -> bool {
    matches!(
        (role, method.name.as_str(), method.signature.as_str()),
        (_, "<init>" | "<clinit>", "()V")
            | ("Application", "onCreate", "()V")
            | (
                "Application",
                "attachBaseContext",
                "(Landroid/content/Context;)V"
            )
            | ("Provider", "onCreate", "()Z")
            | ("Activity", "onCreate", BUNDLE)
            | (
                "AppComponentFactory",
                "instantiateApplication",
                "(Ljava/lang/ClassLoader;Ljava/lang/String;)Landroid/app/Application;"
            )
            | (
                "AppComponentFactory",
                "instantiateProvider",
                "(Ljava/lang/ClassLoader;Ljava/lang/String;)Landroid/content/ContentProvider;"
            )
            | (
                "AppComponentFactory",
                "instantiateActivity",
                "(Ljava/lang/ClassLoader;Ljava/lang/String;Landroid/content/Intent;)Landroid/app/Activity;"
            )
    )
}

fn direct(class: &DexClass, bytes: &[u8]) -> Result<bool> {
    let Some(parent) = &class.parent else {
        return Ok(false);
    };
    let Some(method) = class.method("<init>", "()V") else {
        return Ok(false);
    };
    if !method.direct
        || method.access != 0x10001
        || method.code_units != 4
        || !inheritance::valid_base(&class.descriptor)
    {
        return Ok(false);
    }
    let d = File(bytes);
    let at = method.code_offset.ok_or(Bad)?;
    let registers = d.u16(at)?;
    if !(1..=MAX_REGISTERS).contains(&registers)
        || d.u16(at + 2)? != 1
        || d.u16(at + 4)? != 1
        || d.u16(at + 6)? != 0
        || d.u16(at + 22)? != 0x000e
        || !matches!(d.u16(at + 16)?, 0x1070 | 0x0176)
    {
        return Ok(false);
    }
    let mut work = TEXT;
    let mut symbols = Symbols::checked(&d, &mut work)?;
    constructors::check_super(&mut symbols, at, registers, parent)?;
    Ok(true)
}

impl core::fmt::Display for SignedStartup {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "APK v2 verified · Certificate SHA-256 ")?;
        for b in self.verified.certificate_sha256 {
            write!(f, "{b:02x}")?;
        }
        write!(f, "\nFile SHA-256 ")?;
        for b in self.verified.file_sha256 {
            write!(f, "{b:02x}")?;
        }
        writeln!(
            f,
            "\n{} · {} bytes · primary DEX only (1 of {}), {} bytes, {} classes",
            self.package.escape_default(),
            self.size,
            self.files,
            self.dex_bytes,
            self.classes
        )?;
        writeln!(
            f,
            "Static declarations and direct constructors only. No installation, execution or permissions."
        )?;
        for e in &self.entries {
            write!(f, "{} {}", e.role, e.owner.escape_default())?;
            if !e.present {
                writeln!(f, " absent from primary DEX")?;
                continue;
            }
            if let Some(parent) = &e.parent {
                write!(f, " extends {}", parent.escape_default())?
            }
            writeln!(f)?;
            for m in &e.methods {
                write!(
                    f,
                    "  {}{}",
                    m.name.escape_default(),
                    m.signature.escape_default()
                )?;
                if let Some(at) = m.code_offset {
                    write!(f, " @{at:#x} units={}", m.code_units)?;
                } else {
                    write!(f, " no body")?;
                }
                if m.name == "<init>" && e.direct_constructor {
                    write!(f, " direct parent + return")?
                }
                writeln!(f)?;
            }
        }
        let r = &self.reads;
        writeln!(
            f,
            "Read v2={} bytes/{} calls, page checks={} bytes/{} calls, selected={} bytes",
            r.verification_bytes,
            r.verification_calls,
            r.page_bytes,
            r.page_calls,
            r.selected_bytes
        )?;
        writeln!(
            f,
            "Temporary bytes for {} page hashes={}, cache={}, DEX={}, directory={}. Retained report={} bytes",
            r.pages,
            r.digest_bytes,
            r.cache_bytes,
            self.dex_capacity,
            self.directory_bytes,
            self.retained_bytes()
        )
    }
}
