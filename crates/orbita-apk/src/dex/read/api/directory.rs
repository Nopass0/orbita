//! Small, sorted references into immutable DEX members. No method graph,
//! instruction decoding, execution, permission grants or signer decisions.
use super::*;
use alloc::borrow::Cow;

#[cfg(any(unix, windows))]
#[path = "attachment_reference.rs"]
mod attachment_reference;
#[path = "constructors.rs"]
mod constructors;
pub use constructors::{ActivityLinks, ConstructorLink, InitialField};
#[path = "signed.rs"]
mod signed;
pub use signed::{SignedStartup, StartupClass};
#[path = "modules.rs"]
mod modules;
pub use modules::{
    ArrayCall, ArrayLinks, ArrayMethod, ClassLocation, ModuleClass, ModuleLink, ProviderCode,
    SignedClassPath, SignedModules,
};
#[cfg(any(test, feature = "stream-launch"))]
#[path = "bootstrap.rs"]
pub(crate) mod bootstrap;

const NAME_BYTES: usize = 4 * 1024 * 1024;
const CLASSES: usize = 65_536;
const DEPTH: usize = 64;
const MEMBERS: usize = 4096;
const TEXT: usize = 512 * 1024;

#[derive(Clone, Copy)]
struct Row {
    start: u32,
    len: u16,
    file: u16,
    ordinal: u16,
}

impl Row {
    // These offsets are established by class_name() before publishing a row.
    fn name<'a>(self, parts: &'a [Cow<'_, [u8]>]) -> &'a [u8] {
        let start = self.start as usize;
        &parts[self.file as usize][start..start + self.len as usize]
    }

    fn offset(self, d: &File<'_>) -> Result<usize> {
        Ok(d.word(100)? + self.ordinal as usize * 32)
    }
}

/// Indexed class definitions in one immutable application. Only the bytes of
/// the DEX files and a fixed-width row per definition remain in the index.
/// A lookup describes declarations, never a verified executable target.
pub struct DexIndex<'a> {
    parts: Vec<Cow<'a, [u8]>>,
    rows: Vec<Row>,
}

/// Metadata for one class, excluding inherited members and instruction data.
#[derive(Debug)]
pub struct DexClass {
    /// Canonical DEX number, starting at 1 for classes.dex.
    pub file: usize,
    /// Owner in DEX notation, e.g. Ldev/example/MainActivity;.
    pub descriptor: String,
    /// Direct superclass. It may be external to the APK.
    pub parent: Option<String>,
    /// Uninterpreted class access flags.
    pub access: usize,
    /// Declared interface descriptors, in definition order.
    pub interfaces: Vec<String>,
    /// Number of class fields.
    pub static_fields: usize,
    /// Number of object fields.
    pub instance_fields: usize,
    /// Declarations ordered by name and complete prototype.
    pub methods: Vec<DexMethod>,
}

/// A single method declaration. Checked instruction bounds do not establish
/// the validity or safety of any instruction in the indicated range.
#[derive(Debug)]
pub struct DexMethod {
    /// Method index within this declaration's DEX file.
    pub id: u16,
    /// DEX method name.
    pub name: String,
    /// Full descriptor including arguments and return type.
    pub signature: String,
    /// Direct method list (true) or virtual method list (false).
    pub direct: bool,
    /// Uninterpreted method access flags.
    pub access: usize,
    /// Byte offset of the code_item in its own DEX, absent for native or abstract methods.
    pub code_offset: Option<usize>,
    /// Number of 16-bit units in the instruction array.
    pub code_units: usize,
}

impl DexMethod {
    fn key(&self) -> (&str, &str) {
        (&self.name, &self.signature)
    }
}

impl DexClass {
    /// Find a declaration on this class by exact name and prototype.
    pub fn method(&self, name: &str, signature: &str) -> Option<&DexMethod> {
        let i = self
            .methods
            .binary_search_by(|m| m.key().cmp(&(name, signature)))
            .ok()?;
        self.methods.get(i)
    }
}

impl crate::Package {
    /// Inspect declarations in the same reviewed snapshot after the normal
    /// installability checks. Launch does not build or depend on this index.
    pub fn class_index(&self) -> Result<DexIndex<'_>> {
        self.installable()?;
        let zip = crate::Archive::open(&self.bytes)?;
        let names = self.info.dex_names(&zip)?;
        DexIndex::build(names.len(), crate::DEX_LIMIT, |n, left| {
            zip.extract_cow(names[n - 1], left)?.ok_or(Error::Multidex)
        })
    }
}

impl<'a> DexIndex<'a> {
    /// Host-only static inspection of a local, possibly untrusted archive.
    /// ZIP CRCs and DEX headers are checked. No publisher trust is inferred.
    #[cfg(any(unix, windows))]
    pub fn inspect(bytes: &[u8]) -> Result<Self> {
        let zip = orbita_zip::Index::open(bytes)?;
        let (info, _) = crate::Info::indexed_manifest(&zip)?;
        Self::build(info.dex_files, TOTAL_BYTES, |n, left| {
            Ok(Cow::Owned(
                zip.android_dex(n, left)?.ok_or(Error::Multidex)?,
            ))
        })
    }

    fn build(
        files: usize,
        mut remaining: usize,
        mut read: impl FnMut(usize, usize) -> Result<Cow<'a, [u8]>>,
    ) -> Result<Self> {
        if !(1..=32).contains(&files) {
            return Err(Error::Multidex);
        }
        let mut parts = Vec::with_capacity(files);
        let mut rows = Vec::new();
        let mut names = NAME_BYTES;
        for file in 0..files {
            let bytes = read(file + 1, remaining)?;
            remaining = remaining.checked_sub(bytes.len()).ok_or(Error::Limit)?;
            let d = File(&bytes);
            let mut symbols = Symbols::read(&d, &mut names)?;
            let defs = d.section(96, 32, CLASSES - rows.len())?;
            rows.try_reserve_exact(defs.len())
                .map_err(|_| Error::Limit)?;
            for (ordinal, def) in defs.enumerate() {
                let (start, len) = symbols.class_name(d.word(def)?)?;
                rows.push(Row {
                    start: start as u32,
                    len: len as u16,
                    file: file as u16,
                    ordinal: ordinal as u16,
                });
            }
            parts.push(bytes);
        }
        Self::from_checked_rows(parts, rows)
    }

    // Rows come only from checked DEX tables and refer to this exact
    // immutable member. Keep the final ordering and alias check shared.
    fn from_checked_rows(parts: Vec<Cow<'a, [u8]>>, mut rows: Vec<Row>) -> Result<Self> {
        // DEX definitions are ordered by dependency, not by descriptor.
        // Reject aliases by name even across independent type-id spaces.
        rows.sort_unstable_by(|a, b| a.name(&parts).cmp(b.name(&parts)));
        for pair in rows.windows(2) {
            if pair[0].name(&parts) == pair[1].name(&parts) {
                return Err(if pair[0].file == pair[1].file {
                    Bad
                } else {
                    Error::Multidex
                });
            }
        }
        Ok(Self { parts, rows })
    }

    /// Number of distinct class definitions in all members.
    pub fn classes(&self) -> usize {
        self.rows.len()
    }

    /// Total length of retained DEX members, including any borrowed slices.
    pub fn dex_bytes(&self) -> usize {
        self.parts.iter().map(|p| p.len()).sum()
    }

    /// Allocated directory capacity excluding DEX members and query results.
    pub fn directory_bytes(&self) -> usize {
        self.rows.capacity() * core::mem::size_of::<Row>()
            + self.parts.capacity() * core::mem::size_of::<Cow<'_, [u8]>>()
    }

    fn find(&self, owner: &str) -> Option<Row> {
        let pos = self
            .rows
            .binary_search_by(|r| r.name(&self.parts).cmp(owner.as_bytes()))
            .ok()?;
        Some(self.rows[pos])
    }

    /// Return the owner and successive parents, including the first external
    /// superclass. An absent starting class yields an empty vector. No
    /// interfaces or external definitions are searched.
    pub fn lineage(&self, owner: &str) -> Result<Vec<String>> {
        if owner.len() > 3072 {
            return Err(Error::Limit);
        }
        if !valid_class(owner) {
            return Err(Bad);
        }
        let mut path = Vec::new();
        let mut name = String::from(owner);
        let mut work = TEXT;
        loop {
            let Some(row) = self.find(&name) else {
                if !path.is_empty() {
                    path.push(name);
                }
                break;
            };
            if path.contains(&name) {
                return Err(Bad);
            }
            if path.len() == DEPTH {
                return Err(Error::Limit);
            }
            let d = File(&self.parts[row.file as usize]);
            let mut symbols = Symbols::checked(&d, &mut work)?;
            let parent = symbols.parent(row.offset(&d)?, &name)?;
            path.push(name);
            let Some(parent) = parent else { break };
            name = parent;
        }
        Ok(path)
    }

    /// Check the requested class's local parent chain, field and method IDs,
    /// descriptors and code spans. Unrelated method bodies are never read.
    pub fn class(&self, owner: &str) -> Result<Option<DexClass>> {
        let path = self.lineage(owner)?;
        let Some(row) = self.find(owner) else {
            return Ok(None);
        };
        let d = File(&self.parts[row.file as usize]);
        let mut work = TEXT;
        let mut symbols = Symbols::checked(&d, &mut work)?;
        let def = row.offset(&d)?;
        let mut class = DexClass {
            file: row.file as usize + 1,
            descriptor: String::from(owner),
            parent: path.get(1).cloned(),
            access: d.word(def + 4)?,
            interfaces: Vec::new(),
            static_fields: 0,
            instance_fields: 0,
            methods: Vec::new(),
        };
        symbols.members(def, &mut class)?;
        Ok(Some(class))
    }
}

fn valid_class(name: &str) -> bool {
    name.strip_prefix('L')
        .and_then(|s| s.strip_suffix(';'))
        .is_some_and(|path| path.split('/').all(valid_identifier))
}

// The two descriptor paths use exactly the same ASCII alphabet.
// A slash separates components and is never an identifier character.
static IDENTIFIER_BYTE: [bool; 256] = {
    let mut table = [false; 256];
    let mut i = 0;
    while i < table.len() {
        let b = i as u8;
        table[i] = b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$' | b'-');
        i += 1;
    }
    table
};

fn valid_identifier(s: &str) -> bool {
    !s.is_empty()
        && s.chars().all(|c| {
            (c.is_ascii() && IDENTIFIER_BYTE[c as usize])
                || matches!(c, '\u{a1}'..='\u{1fff}' | '\u{2010}'..='\u{2027}'
                    | '\u{2030}'..='\u{d7ff}' | '\u{e000}'..='\u{ffef}')
        })
}

fn valid_ascii_class(bytes: &[u8]) -> bool {
    let [b'L', path @ .., b';'] = bytes else {
        return false;
    };
    let mut named = false;
    for &byte in path {
        if IDENTIFIER_BYTE[byte as usize] {
            named = true;
        } else if byte == b'/' && named {
            named = false;
        } else {
            return false;
        }
    }
    named
}

#[cfg(test)]
#[path = "descriptor_tests.rs"]
mod descriptor_tests;

impl Symbols<'_, '_> {
    // DEX uses MUTF-8. For BMP characters other than NUL the bytes agree
    // with canonical UTF-8. Reject surrogate pairs in indexed descriptors.
    fn class_name(&mut self, id: usize) -> Result<(usize, usize)> {
        let index = self.d.word(self.types.at(id)?)?;
        let mut p = self.d.data(self.d.word(self.strings.at(index)?)?, 1)?;
        let units = self.d.leb(&mut p)?;
        if units > 1024 {
            return Err(Error::Limit);
        }
        // Every MUTF-8 unit needs at least one byte. A zero exactly
        // at the minimum length admits only single-byte units. Check
        // the complete grammar, including embedded zeroes, in one pass.
        let bytes = &self.d.0[p..];
        let len = if bytes.get(units) == Some(&0) {
            if !valid_ascii_class(&bytes[..units]) {
                return Err(Bad);
            }
            units
        } else {
            let len = bytes
                .iter()
                .take(units * 3 + 1)
                .position(|&b| b == 0)
                .ok_or(Bad)?;
            let s = core::str::from_utf8(&bytes[..len]).map_err(|_| Bad)?;
            if s.chars().count() != units || !valid_class(s) {
                return Err(Bad);
            }
            len
        };
        *self.work = self.work.checked_sub(len + 1).ok_or(Error::Limit)?;
        Ok((p, len))
    }

    fn parent(&mut self, def: usize, owner: &str) -> Result<Option<String>> {
        let id = self.d.word(def + 8)?;
        if id == u32::MAX as usize {
            return if owner == "Ljava/lang/Object;" {
                Ok(None)
            } else {
                Err(Bad)
            };
        }
        let parent = self.ty(id)?;
        if owner == "Ljava/lang/Object;" || !valid_class(&parent) {
            return Err(Bad);
        }
        Ok(Some(parent))
    }
}

pub(in crate::dex::read) fn type_letter(s: &str, allow_void: bool) -> Result<u8> {
    let element = s.trim_start_matches('[');
    let rank = s.len() - element.len();
    if rank > 255
        || !(matches!(element, "B" | "C" | "D" | "F" | "I" | "J" | "S" | "Z")
            || (allow_void && s == "V")
            || valid_class(element))
    {
        return Err(Bad);
    }
    Ok(if rank == 0 {
        element.as_bytes()[0]
    } else {
        b'L'
    })
}

impl Symbols<'_, '_> {
    fn members(&mut self, def: usize, class: &mut DexClass) -> Result<()> {
        let d = self.d;
        let owner = d.word(def)?;
        let interfaces = d.word(def + 12)?;
        if interfaces != 0 {
            d.data(interfaces, 4)?;
            let count = d.word(interfaces)?;
            if count > MEMBERS {
                return Err(Error::Limit);
            }
            for i in 0..count {
                let index = d.u16(interfaces + 4 + 2 * i)?;
                if index == owner {
                    return Err(Bad);
                }
                let interface = self.ty(index)?;
                if !valid_class(&interface) || interface == class.descriptor {
                    return Err(Bad);
                }
                class.interfaces.push(interface);
            }
            // Interfaces retain declaration order, which may differ from type-id order.
            let mut names: Vec<_> = class.interfaces.iter().collect();
            names.sort_unstable();
            if names.windows(2).any(|w| w[0] == w[1]) {
                return Err(Bad);
            }
        }
        let mut p = d.word(def + 24)?;
        if p == 0 {
            return Ok(());
        }
        d.data(p, 1)?;
        class.static_fields = d.leb(&mut p)?;
        class.instance_fields = d.leb(&mut p)?;
        let direct = d.leb(&mut p)?;
        let virtuals = d.leb(&mut p)?;
        let fields = Table::read(d, 80, 8)?;
        let field_count = class
            .static_fields
            .checked_add(class.instance_fields)
            .ok_or(Bad)?;
        let methods = direct.checked_add(virtuals).ok_or(Bad)?;
        if field_count > fields.count || methods > self.methods.count {
            return Err(Bad);
        }
        if field_count > MEMBERS || methods > MEMBERS {
            return Err(Error::Limit);
        }
        let mut ids = Vec::with_capacity(field_count);
        for (static_field, count) in [(true, class.static_fields), (false, class.instance_fields)] {
            let mut id = 0;
            for i in 0..count {
                id = next_id(d, &mut p, id, i)?;
                let at = fields.at(id)?;
                if d.u16(at)? != owner || (d.leb(&mut p)? & 8 != 0) != static_field {
                    return Err(Bad);
                }
                type_letter(&self.ty(d.u16(at + 2)?)?, false)?;
                if !valid_identifier(&self.symbol(d.word(at + 4)?)?) {
                    return Err(Bad);
                }
                ids.push(id as u16);
            }
        }
        ids.sort_unstable();
        if ids.windows(2).any(|w| w[0] == w[1]) {
            return Err(Bad);
        }
        class
            .methods
            .try_reserve_exact(methods)
            .map_err(|_| Error::Limit)?;
        for (direct, count) in [(true, direct), (false, virtuals)] {
            let mut id = 0;
            for i in 0..count {
                id = next_id(d, &mut p, id, i)?;
                let row = self.methods.at(id)?;
                let access = d.leb(&mut p)?;
                let code = d.leb(&mut p)?;
                // Direct methods must be private, static or constructors.
                if d.u16(row)? != owner || (access & 0x1000a != 0) != direct {
                    return Err(Bad);
                }
                let (name, proto) = self.signature(row)?;
                if !matches!(name.as_str(), "<init>" | "<clinit>") && !valid_identifier(&name) {
                    return Err(Bad);
                }
                let absent = access & (0x100 | 0x400) != 0;
                if (code == 0) != absent {
                    return Err(Bad);
                }
                let mut code_units = 0;
                if code != 0 {
                    d.data(code, 4)?;
                    code_units = d.word(code + 12)?;
                    if code_units == 0 {
                        return Err(Bad);
                    }
                    d.at(code + 16, code_units.checked_mul(2).ok_or(Bad)?)?;
                }
                class.methods.push(DexMethod {
                    id: u16::try_from(id).map_err(|_| Bad)?,
                    name,
                    signature: proto.descriptor,
                    direct,
                    access,
                    code_offset: (!absent).then_some(code),
                    code_units,
                });
            }
        }
        class.methods.sort_unstable_by(|a, b| a.key().cmp(&b.key()));
        if class
            .methods
            .windows(2)
            .any(|pair| pair[0].key() == pair[1].key())
        {
            return Err(Bad);
        }
        Ok(())
    }
}

fn next_id(d: &File<'_>, p: &mut usize, id: usize, i: usize) -> Result<usize> {
    let delta = d.leb(p)?;
    if i != 0 && delta == 0 {
        return Err(Bad);
    }
    id.checked_add(delta).ok_or(Bad)
}

#[cfg(all(test, any(unix, windows)))]
#[test]
#[ignore = "requires original ORBITA_TELEGRAM_X_APK and ORBITA_TELEGRAM_X_1752_APK"]
fn telegram_x_static_context_fields_match_the_original_dex_without_execution() {
    extern crate std;
    for (source, owner, name, field_name, slot, reads) in [
        ("ORBITA_TELEGRAM_X_APK", "Lia0;", "b", "b", 0x413c, [3, 11]),
        (
            "ORBITA_TELEGRAM_X_1752_APK",
            "LX7/T;",
            "M",
            "a",
            0x20e5,
            [0, 9],
        ),
    ] {
        let bytes = std::fs::read(std::env::var_os(source).unwrap()).unwrap();
        let index = DexIndex::inspect(&bytes).unwrap();
        let class = index.class(owner).unwrap().unwrap();
        let d = File(&index.parts[class.file - 1]);
        let method = class.method(name, "(Landroid/content/Context;)V").unwrap();
        let code = method.code_offset.unwrap();
        // Both helpers also need a class initializer and exception handling.
        assert!(class.method("<clinit>", "()V").is_some());
        assert!(d.u16(code + 6).unwrap() > 0);
        for (offset, opcode) in [(reads[0], 0x62), (reads[1], 0x62), (17, 0x69)] {
            assert!(offset + 1 < method.code_units);
            let at = code + 16 + offset * 2;
            assert_eq!(d.u16(at).unwrap() & 255, opcode);
            assert_eq!(d.u16(at + 2).unwrap(), slot);
        }
        let declaration = index.find(owner).unwrap().offset(&d).unwrap();
        let mut fields = d.word(declaration + 24).unwrap();
        for _ in 0..4 {
            d.leb(&mut fields).unwrap();
        }
        let mut id = 0;
        let mut flags = None;
        for i in 0..class.static_fields {
            id = next_id(&d, &mut fields, id, i).unwrap();
            let access = d.leb(&mut fields).unwrap();
            if id == slot {
                flags = Some(access);
            }
        }
        assert_eq!(flags, Some(9));
        let row = d.word(84).unwrap() + slot * 8;
        let mut work = TEXT;
        let mut symbols = Symbols::checked(&d, &mut work).unwrap();
        assert_eq!(symbols.ty(d.u16(row).unwrap()).unwrap(), owner);
        assert_eq!(symbols.ty(d.u16(row + 2).unwrap()).unwrap(), CONTEXT);
        assert_eq!(
            symbols.symbol(d.word(row + 4).unwrap()).unwrap(),
            field_name
        );
        std::println!(
            "{source} {owner}->{field_name} Context field={slot:#x} sget={reads:?} sput=17"
        );
    }
}

#[cfg(all(test, any(unix, windows)))]
#[test]
#[ignore = "requires original ORBITA_TELEGRAM_X_APK and ORBITA_TELEGRAM_X_1752_APK"]
fn telegram_x_class_queries_match_the_original_invokes_without_execution() {
    extern crate std;
    for (source, named) in [
        ("ORBITA_TELEGRAM_X_APK", false),
        ("ORBITA_TELEGRAM_X_1752_APK", true),
    ] {
        let bytes = std::fs::read(std::env::var_os(source).unwrap()).unwrap();
        let index = DexIndex::inspect(&bytes).unwrap();
        let d = File(&index.parts[0]);
        let mut work = TEXT;
        let mut symbols = Symbols::checked(&d, &mut work).unwrap();
        let mut check = |owner, name, signature, offset: usize, receiver| {
            let class = index.class(owner).unwrap().unwrap();
            assert_eq!(class.file, 1);
            let method = class.method(name, signature).unwrap();
            let code = method.code_offset.unwrap();
            let registers = d.u16(code).unwrap();
            let mut at = code + 16 + offset * 2;
            let mut input = receiver;
            for (i, expected) in [Call::GetClass, Call::ClassName].into_iter().enumerate() {
                assert!(offset + 4 * i + 3 < method.code_units);
                assert_eq!(d.u16(at).unwrap(), 0x106e);
                assert_eq!(d.u16(at + 4).unwrap(), input);
                assert!(input < registers);
                let row = symbols.methods.at(d.u16(at + 2).unwrap()).unwrap();
                let class = symbols.ty(d.u16(row).unwrap()).unwrap();
                let (method, proto) = symbols.signature(row).unwrap();
                let target = Target::framework(&class, false, &method, &proto).unwrap();
                assert_eq!(target.call, expected);
                assert!(target.returns && !target.is_static && target.argc == 1);
                std::println!(
                    "{source} {owner}->{name} +{} {class}->{method}{}",
                    offset + 4 * i,
                    proto.descriptor
                );
                let next = d.u16(at + 6).unwrap();
                if !named {
                    assert!(!matches!(next & 255, 0x0a..=0x0c));
                    break;
                }
                assert_eq!(next & 255, 0x0c);
                input = next >> 8;
                assert!(input < registers);
                at += 8;
            }
        };
        if named {
            check(
                "LD2/B;",
                "b",
                "(Landroid/content/Context;Ljava/lang/String;Landroidx/work/WorkerParameters;)Landroidx/work/c;",
                114,
                9,
            );
            check("LA0/e;", "o", "()V", 68, 0);
        } else {
            check(
                "Lorg/thunderdog/challegram/BaseApplication;",
                "onCreate",
                "()V",
                40,
                3,
            );
            for offset in [0, 36] {
                check("Lia0;", "b", "(Landroid/content/Context;)V", offset, 2);
            }
            for (offset, register) in [(45, 0), (1701, 1)] {
                check(
                    "Ljo;",
                    "onCreate",
                    "(Landroid/os/Bundle;)V",
                    offset,
                    register,
                );
            }
        }
    }
}

#[cfg(all(test, any(unix, windows)))]
#[path = "long_tests.rs"]
mod long_tests;

#[cfg(all(test, any(unix, windows)))]
#[path = "instance_tests.rs"]
mod instance_tests;

#[cfg(all(test, any(unix, windows)))]
#[path = "document_tests.rs"]
mod document_tests;

#[cfg(all(test, any(unix, windows)))]
#[path = "factory_tests.rs"]
mod factory_tests;
