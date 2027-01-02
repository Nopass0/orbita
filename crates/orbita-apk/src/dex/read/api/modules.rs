//! Bound the working set of a signed multi-DEX review. Only one decoded
//! DEX is live. All names used in pass two are owned by the catalog or by
//! the report, not borrowed from the range cache.
use super::*;
use crate::{Info, SignatureError, SignedReads, VerifiedSignature, signature::ModuleReview};
use core::mem::size_of;
#[path = "module_provider.rs"]
mod body;
#[path = "module_links.rs"]
mod linking;
pub use body::ProviderCode;
#[path = "class_path.rs"]
mod class_path;
pub use class_path::{ArrayCall, ArrayLinks, ArrayMethod, ClassLocation, SignedClassPath};
#[cfg(test)]
#[path = "module_tests.rs"]
mod tests;

const ROOTS: usize = 64;
const POOL: usize = 2 * NAME_BYTES;
const OBJECT: &str = "Ljava/lang/Object;";

/// File-local identities for one selected manifest class or a parent.
/// Classes have not been instantiated, registered or granted permissions.
#[derive(Debug)]
pub struct ModuleClass {
    /// Role from the manifest, also carried by local ancestors.
    pub role: &'static str,
    /// Full class descriptor in this file.
    pub owner: String,
    /// Direct superclass descriptor from class_def.
    pub parent: String,
    /// One-based DEX number.
    pub file: usize,
    /// Local type descriptor index, not a global class handle.
    pub type_id: usize,
    /// Selected declarations and checked code bounds. No code is run.
    pub methods: Vec<DexMethod>,
    /// The two field-free, constant-return provider startup methods, when
    /// both were completely checked. No provider registration is performed.
    pub provider: Option<ProviderCode>,
    access: usize,
    parent_type: usize,
    super_call: Option<usize>,
    super_create: Option<usize>,
}

/// An APK-local Activity reference joining two DEX files. Only a
/// constructor link certifies an actual first instruction. A lifecycle
/// method_id can be present even when the call is unreachable.
#[derive(Debug)]
pub struct ModuleLink {
    /// One-based number of the file that refers to the method.
    pub source: usize,
    /// Local method_id in the referring file.
    pub reference: usize,
    /// Class named by the source method_id.
    pub requested: String,
    /// Name of the selected method.
    pub name: &'static str,
    /// Exact method descriptor.
    pub signature: &'static str,
    /// One-based number of the file defining the body.
    pub target: usize,
    /// Class defining the body, possibly a more distant ancestor.
    pub owner: String,
    /// Local method_id in the defining file.
    pub method: usize,
    /// Byte offset of code_item in the defining file.
    pub offset: usize,
}

/// Read-only multi-DEX manifest and linkage review. All DEX members were
/// checked at the ZIP and DEX directory level. Only selected declarations
/// and initial constructor calls were examined. Neither the report nor
/// any numeric ID in it can authorize code execution or access to storage.
#[derive(Debug)]
pub struct SignedModules {
    /// Whole APK v2 proof including the certificate and file hashes.
    pub verified: VerifiedSignature,
    /// Authenticated range transfers, digest table and page allocation.
    pub reads: SignedReads,
    /// Untrusted package identifier of the signed manifest.
    pub package: String,
    /// Number of contiguous DEX files checked in the first pass.
    pub files: usize,
    /// Number of files needed again for selected declarations.
    pub selected: usize,
    /// Decoded bytes in the first pass.
    pub dex_bytes: usize,
    /// Additional decoded bytes in the second pass.
    pub selected_bytes: usize,
    /// Largest simultaneous decoded member allocation, excluding ZIP
    /// scratch, the catalog, temporary symbols, and allocator overhead.
    pub dex_capacity: usize,
    /// First-pass name pool and class rows, released before pass two.
    pub directory_bytes: usize,
    /// Highest temporary single-file directory capacity of pass two.
    pub local_directory_bytes: usize,
    /// Unique class definitions across all DEX files.
    pub classes: usize,
    /// Selected startup declarations. The order does not prescribe execution.
    pub entries: Vec<ModuleClass>,
    /// Cross-file references on the launcher hierarchy. Local calls and
    /// platform imports are deliberately outside this list.
    pub links: Vec<ModuleLink>,
}

#[derive(Clone, Copy, Default)]
struct Span {
    at: u32,
    len: u16,
}
impl Span {
    fn range(self) -> core::ops::Range<usize> {
        let start = self.at as usize;
        start..start + self.len as usize
    }

    fn get(self, text: &str) -> &str {
        &text[self.range()]
    }
}

struct Class {
    owner: Span,
    parent: Span,
    flags: u32,
    file: u16,
    ty: u16,
    parent_id: u16,
}

#[derive(Default)]
struct Directory {
    text: String,
    rows: Vec<Class>,
    declarations: usize,
    #[cfg(feature = "stream-launch")]
    cross: class_path::Imports,
    // Preserve the original work budget across DEX members even when
    // many local references share one retained descriptor.
    referenced_bytes: usize,
}

impl Directory {
    fn charge(&mut self, bytes: usize) -> Result<()> {
        self.referenced_bytes = self
            .referenced_bytes
            .checked_add(bytes)
            .filter(|&n| n <= POOL)
            .ok_or(Error::Limit)?;
        Ok(())
    }

    fn intern(&mut self, bytes: &[u8], cached: Option<&mut Span>) -> Result<Span> {
        self.charge(bytes.len())?;
        if let Some(span) = cached.as_deref()
            && span.len != 0
        {
            if span.get(&self.text).as_bytes() != bytes {
                return Err(Bad);
            }
            return Ok(*span);
        }
        let span = self.add(bytes)?;
        if let Some(slot) = cached {
            *slot = span;
        }
        Ok(span)
    }

    fn add(&mut self, bytes: &[u8]) -> Result<Span> {
        let value = core::str::from_utf8(bytes).map_err(|_| Bad)?;
        let end = self
            .text
            .len()
            .checked_add(bytes.len())
            .ok_or(Error::Limit)?;
        if end > POOL {
            return Err(Error::Limit);
        }
        if end > self.text.capacity() {
            let next = (2 * self.text.capacity()).clamp(4096, POOL).max(end);
            self.text
                .try_reserve_exact(next - self.text.len())
                .map_err(|_| Error::Limit)?;
        }
        let span = Span {
            at: self.text.len() as u32,
            len: u16::try_from(value.len()).map_err(|_| Error::Limit)?,
        };
        self.text.push_str(value);
        Ok(span)
    }

    fn index(&mut self, file: usize, bytes: &[u8]) -> Result<Counts> {
        self.index_member(file, bytes, None)
    }

    // For an Application attachment retain offsets into the same primary
    // bytes. Never hash, parse or decompress this member a second time.
    fn index_member(
        &mut self,
        file: usize,
        bytes: &[u8],
        mut primary: Option<&mut Vec<Row>>,
    ) -> Result<Counts> {
        let d = File(bytes);
        let mut work = POOL
            .checked_sub(self.referenced_bytes)
            .ok_or(Error::Limit)?;
        let mut symbols = Symbols::read(&d, &mut work)?;
        let defs = d.section(96, 32, CLASSES - self.rows.len())?;
        self.rows
            .try_reserve_exact(defs.len())
            .map_err(|_| Error::Limit)?;
        if let Some(rows) = &mut primary {
            if file != 1 || !rows.is_empty() {
                return Err(Bad);
            }
            rows.try_reserve_exact(defs.len())
                .map_err(|_| Error::Limit)?;
        }
        #[cfg(feature = "stream-launch")]
        if primary.is_some() {
            // Failure disables only the optional cross-file call projection.
            self.cross = class_path::Imports::primary(&d).unwrap_or_default();
        }
        // Local type IDs can name unrelated classes in the next member.
        // A nonempty slot means this exact local type ID was checked in
        // this immutable member. Repeated parent references still consume
        // both budgets. Never carry the slots into another DEX.
        let mut names = Vec::new();
        if defs.len() > 1 && names.try_reserve_exact(symbols.types.count).is_ok() {
            names.resize(symbols.types.count, Span::default());
        }
        for (ordinal, def) in defs.enumerate() {
            let ty = d.word(def)?;
            let (at, n) = symbols.class_name(ty)?;
            if let Some(rows) = &mut primary {
                rows.push(Row {
                    start: at as u32,
                    len: n as u16,
                    file: 0,
                    ordinal: ordinal as u16,
                });
            }
            self.declarations += n + 1;
            if self.declarations > NAME_BYTES {
                return Err(Error::Limit);
            }
            let owner = self.intern(d.at(at, n)?, names.get_mut(ty))?;
            let parent_id = d.word(def + 8)?;
            if owner.get(&self.text) == OBJECT || parent_id == ty || parent_id == u32::MAX as usize
            {
                return Err(Bad);
            }
            let parent = if let Some(&span) = names.get(parent_id).filter(|s| s.len != 0) {
                let len = usize::from(span.len);
                // class_name charges one extra byte for the terminator.
                *symbols.work = symbols.work.checked_sub(len + 1).ok_or(Error::Limit)?;
                self.charge(len)?;
                span
            } else {
                let (at, n) = symbols.class_name(parent_id)?;
                self.intern(d.at(at, n)?, names.get_mut(parent_id))?
            };
            #[cfg(feature = "stream-launch")]
            if file > 1
                && self
                    .cross
                    .capture(&d, def, owner.get(&self.text), parent.get(&self.text), file)
                    .is_err()
            {
                self.cross = class_path::Imports::default();
            }
            self.rows.push(Class {
                owner,
                parent,
                flags: d.word(def + 4)? as u32,
                file: file as u16,
                ty: u16::try_from(ty).map_err(|_| Bad)?,
                parent_id: u16::try_from(parent_id).map_err(|_| Bad)?,
            });
        }
        Ok(Counts {
            types: symbols.types.count,
            methods: symbols.methods.count,
        })
    }

    fn finish(&mut self) -> Result<()> {
        // Spans were checked when inserted. UTF-8 byte order is str
        // order, without rechecking boundaries on every comparison.
        let text = self.text.as_bytes();
        let owner = |class: &Class| &text[class.owner.range()];
        self.rows.sort_unstable_by_key(owner);
        if self
            .rows
            .windows(2)
            .any(|pair| owner(&pair[0]) == owner(&pair[1]))
        {
            return Err(Error::Multidex);
        }
        Ok(())
    }

    fn get(&self, name: &str) -> Option<&Class> {
        let index = self
            .rows
            .binary_search_by_key(&name, |c| c.owner.get(&self.text))
            .ok()?;
        self.rows.get(index)
    }
}

#[derive(Clone, Copy)]
struct Counts {
    types: usize,
    methods: usize,
}

struct Review {
    package: String,
    roots: Vec<(&'static str, String)>,
    catalog: Directory,
    counts: Vec<Counts>,
    entries: Vec<ModuleClass>,
    selected: usize,
    dex_bytes: usize,
    selected_bytes: usize,
    dex_capacity: usize,
    directory_bytes: usize,
    local_directory_bytes: usize,
    classes: usize,
}

impl ModuleReview for Review {
    fn manifest(info: Info) -> Result<Self> {
        let mut roots = Vec::new();
        let mut add = |role: &'static str, name: &str| -> Result<()> {
            if roots.len() >= ROOTS {
                return Err(Error::Limit);
            }
            roots.push((role, format!("L{};", name.replace('.', "/"))));
            Ok(())
        };
        for (kind, name) in &info.components {
            if matches!(*kind, "AppComponentFactory" | "Application" | "Provider") {
                add(kind, name)?;
            }
        }
        if let Some(name) = info.entry_activity() {
            add("Activity", name)?;
        }
        Ok(Self {
            package: info.id,
            roots,
            catalog: Directory::default(),
            counts: Vec::new(),
            entries: Vec::new(),
            selected: 0,
            dex_bytes: 0,
            selected_bytes: 0,
            dex_capacity: 0,
            directory_bytes: 0,
            local_directory_bytes: 0,
            classes: 0,
        })
    }

    fn index(&mut self, file: usize, bytes: &[u8], capacity: usize) -> Result<()> {
        if file != self.counts.len() + 1 || file > 32 {
            return Err(Error::Multidex);
        }
        self.dex_capacity = self.dex_capacity.max(capacity);
        self.dex_bytes += bytes.len();
        self.counts.push(self.catalog.index(file, bytes)?);
        Ok(())
    }

    fn select(&mut self) -> Result<u32> {
        self.catalog.finish()?;
        self.classes = self.catalog.rows.len();
        self.directory_bytes =
            self.catalog.rows.capacity() * size_of::<Class>() + self.catalog.text.capacity();
        let mut selected = 0;
        for (role, root) in &self.roots {
            let mut owner = root.as_str();
            for depth in 0..=inheritance::MAX_BASES + 1 {
                let end = matches!(
                    (*role, owner),
                    ("Activity", ACTIVITY | LIST_ACTIVITY)
                        | ("Application", APPLICATION)
                        | ("AppComponentFactory", FACTORY)
                        | ("Provider", PROVIDER)
                );
                if end {
                    if self.catalog.get(owner).is_some() {
                        return Err(Error::Framework);
                    }
                    break;
                }
                if depth > inheritance::MAX_BASES || !inheritance::valid_base(owner) {
                    return Err(Error::Framework);
                }
                let row = self.catalog.get(owner).ok_or(Error::Framework)?;
                if row.flags & 0x200 != 0
                    || (depth == 0 && row.flags & 0x407 != 1)
                    || (depth != 0 && row.flags & 0x10 != 0)
                {
                    return Err(Error::Framework);
                }
                let parent = row.parent.get(&self.catalog.text);
                if let Some(base) = self.catalog.get(parent)
                    && !constructors::accessible(parent, owner, base.flags as usize, false)
                {
                    return Err(Error::Framework);
                }
                if !self
                    .entries
                    .iter()
                    .any(|e| e.owner == owner && e.role == *role)
                {
                    if self.entries.len() >= ROOTS {
                        return Err(Error::Limit);
                    }
                    selected |= 1u32 << (row.file - 1);
                    self.entries.push(ModuleClass {
                        role,
                        owner: owner.into(),
                        parent: parent.into(),
                        file: row.file as usize,
                        type_id: row.ty as usize,
                        access: row.flags as usize,
                        methods: Vec::new(),
                        provider: None,
                        parent_type: row.parent_id as usize,
                        super_call: None,
                        super_create: None,
                    });
                }
                owner = parent;
            }
        }
        // All retained descriptors are now owned. Free every unselected name
        // and class row before any DEX member of the second pass is allocated.
        self.catalog = Directory::default();
        self.roots = Vec::new();
        Ok(selected)
    }

    fn inspect(&mut self, file: usize, bytes: &[u8], capacity: usize) -> Result<()> {
        self.dex_capacity = self.dex_capacity.max(capacity);
        self.selected += 1;
        self.selected_bytes += bytes.len();
        let index = DexIndex::build(1, DEX_BYTES, |_, _| Ok(Cow::Borrowed(bytes)))?;
        self.local_directory_bytes = self.local_directory_bytes.max(index.directory_bytes());
        linking::select(file, &index, &mut self.entries)
    }
}

impl SignedModules {
    /// Verify the complete APK v2 signature, retaining only page digests.
    /// Every later page is compared to the same version. Supply exact
    /// reads of at most 64 KiB. A revoked or changing file aborts both passes.
    pub fn read_at(
        size: usize,
        read: impl FnMut(usize, &mut [u8]) -> Option<usize>,
    ) -> core::result::Result<Self, SignatureError> {
        let (verified, reads, r) = crate::signature::modules::<Review>(size, read)?;
        let links = linking::resolve(&r.counts, &r.entries)?;
        Ok(Self {
            verified,
            reads,
            package: r.package,
            files: r.counts.len(),
            selected: r.selected,
            dex_bytes: r.dex_bytes,
            selected_bytes: r.selected_bytes,
            dex_capacity: r.dex_capacity,
            directory_bytes: r.directory_bytes,
            local_directory_bytes: r.local_directory_bytes,
            classes: r.classes,
            entries: r.entries,
            links,
        })
    }

    /// Heap capacities retained in the returned value plus inline fields.
    /// Excludes the allocator, transferred source bytes and textual formatting.
    pub fn retained_bytes(&self) -> usize {
        let mut n = size_of::<Self>()
            + self.package.capacity()
            + self.entries.capacity() * size_of::<ModuleClass>()
            + self.links.capacity() * size_of::<ModuleLink>();
        for e in &self.entries {
            n += e.owner.capacity()
                + e.parent.capacity()
                + e.methods.capacity() * size_of::<DexMethod>();
            for m in &e.methods {
                n += m.name.capacity() + m.signature.capacity()
            }
        }
        for link in &self.links {
            n += link.owner.capacity() + link.requested.capacity()
        }
        n
    }
}

impl core::fmt::Display for SignedModules {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "APK v2 verified · Certificate SHA-256 ")?;
        for b in self.verified.certificate_sha256 {
            write!(f, "{b:02x}")?
        }
        write!(f, "\nFile SHA-256 ")?;
        for b in self.verified.file_sha256 {
            write!(f, "{b:02x}")?
        }
        writeln!(
            f,
            "\n{} · {} DEX · {} classes · {} DEX selected",
            self.package.escape_default(),
            self.files,
            self.classes,
            self.selected
        )?;
        writeln!(
            f,
            "Static links and selected provider checks. No installation, execution or permissions."
        )?;
        for entry in &self.entries {
            writeln!(
                f,
                "{} DEX{} type {} {} · {} declarations",
                entry.role,
                entry.file,
                entry.type_id,
                entry.owner.escape_default(),
                entry.methods.len()
            )?;
        }
        for e in &self.entries {
            if let Some(p) = &e.provider {
                write!(
                    f,
                    "Provider pair DEX{} #{} and #{} · {} operations",
                    e.file, p.init, p.create, p.operations
                )?;
                if let Some(size) = p.native_bytes {
                    write!(f, " · temporary native image {size} bytes")?;
                }
                writeln!(f, " · no registration")?;
            }
        }
        for l in &self.links {
            let kind = if l.name == "<init>" {
                "constructor call"
            } else {
                "table reference"
            };
            writeln!(
                f,
                "{kind} DEX{} #{} {}->{}{} to DEX{} #{} {} @{:#x}",
                l.source,
                l.reference,
                l.requested.escape_default(),
                l.name,
                l.signature,
                l.target,
                l.method,
                l.owner.escape_default(),
                l.offset
            )?;
        }
        writeln!(
            f,
            "Decoded {} + {} bytes · peak DEX capacity {} bytes · temporary directories {} / {} bytes",
            self.dex_bytes,
            self.selected_bytes,
            self.dex_capacity,
            self.directory_bytes,
            self.local_directory_bytes
        )?;
        write!(
            f,
            "Read {} + {} bytes · digest table {} · page {} · retained {} bytes",
            self.reads.verification_bytes,
            self.reads.page_bytes,
            self.reads.digest_bytes,
            self.reads.cache_bytes,
            self.retained_bytes()
        )
    }
}
