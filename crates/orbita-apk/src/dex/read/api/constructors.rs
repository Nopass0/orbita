//! Early constructor linking. Only the first super call and a narrowly
//! defined field initializer are checked. No static initializers, callee
//! bodies, signature verification, permission decisions or execution.
use super::*;

/// Cross-DEX links for the manifest Activity of one immutable APK version.
/// Pure data with no executable entry point or indication of publisher trust.
#[derive(Debug, Eq, PartialEq)]
pub struct ActivityLinks {
    /// Unverified package identifier from AndroidManifest.xml.
    pub package: String,
    /// Number of root DEX files whose CRCs and headers were checked.
    pub dex_files: usize,
    /// Sum of their decoded lengths.
    pub dex_bytes: usize,
    /// Number of unique class declarations.
    pub classes: usize,
    /// Ordered from the launcher to the last local Activity base.
    pub constructors: Vec<ConstructorLink>,
    /// A complete single-field initializer immediately following super,
    /// if the launcher's constructor has this exact supported shape.
    pub initial_field: Option<InitialField>,
}

/// The initial direct call in one local no-argument Activity constructor.
#[derive(Debug, Eq, PartialEq)]
pub struct ConstructorLink {
    /// Class descriptor at the calling site.
    pub owner: String,
    /// One-based DEX number of the calling class.
    pub file: usize,
    /// Offset of the local constructor's code_item.
    pub code_offset: usize,
    /// Exact direct superclass named by both the declaration and the call.
    pub parent: String,
    /// One-based DEX containing the target. None means Android's Activity.
    pub parent_file: Option<usize>,
}

/// A local object construction followed by an assignment to this Activity.
/// This names a real declared constructor, without claiming its body can run.
#[derive(Debug, Eq, PartialEq)]
pub struct InitialField {
    /// Name of the declared, non-static Activity field.
    pub name: String,
    /// Exact descriptor shared by the allocation, constructor and field.
    pub class: String,
    /// Full constructor descriptor from the invocation.
    pub prototype: String,
    /// One-based DEX containing the constructed class.
    pub file: usize,
    /// Offset of the target constructor's code_item in its own DEX.
    pub code_offset: usize,
}

impl core::fmt::Display for ActivityLinks {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        writeln!(
            f,
            "DEX structure only, signature unverified, no code executed or permissions granted"
        )?;
        writeln!(
            f,
            "{} · {} DEX · {} bytes · {} classes",
            self.package.escape_default(),
            self.dex_files,
            self.dex_bytes,
            self.classes
        )?;
        for link in &self.constructors {
            write!(
                f,
                "DEX{} {} <init>()V @{:#x} -> ",
                link.file,
                link.owner.escape_default(),
                link.code_offset
            )?;
            if let Some(number) = link.parent_file {
                write!(f, "DEX{number} ")?;
            }
            writeln!(f, "{}", link.parent.escape_default())?;
        }
        if let Some(field) = &self.initial_field {
            writeln!(
                f,
                "field {} <- DEX{} {} <init>{} @{:#x}",
                field.name.escape_default(),
                field.file,
                field.class.escape_default(),
                field.prototype.escape_default(),
                field.code_offset
            )?;
        }
        Ok(())
    }
}

impl ActivityLinks {
    /// Read only ZIP structure, the manifest and canonical root DEX files.
    /// Give a stable source and report the exact count for each read of at
    /// most 64 KiB. A short read or changed structure aborts the query.
    /// No APK signature, JNI library or application behavior is checked.
    pub fn read_at(
        size: usize,
        mut read: impl FnMut(usize, &mut [u8]) -> Option<usize>,
    ) -> Result<Self> {
        let mut failed = false;
        let result = (|| {
            let (raw, mut parts) = orbita_zip::AndroidDex::open(size, |at, out| {
                let count = read(at, out);
                failed |= count != Some(out.len());
                count
            })?;
            let info = crate::Info::manifest(&raw)?;
            let entry = info.entry_activity().ok_or(Error::Launcher)?;
            let owner = format!("L{};", entry.replace('.', "/"));
            drop(raw);
            let index = DexIndex::build(parts.files(), 24 << 20, |n, _| {
                Ok(Cow::Owned(parts.take(n)?))
            })?;
            index.links(info.id, &owner)
        })();
        if failed { Err(Error::Storage) } else { result }
    }
}

pub(super) fn accessible(owner: &str, caller: &str, access: usize, subclass: bool) -> bool {
    match access & 7 {
        1 => true,
        0 => inheritance::namespace(owner) == inheritance::namespace(caller),
        4 => subclass || inheritance::namespace(owner) == inheritance::namespace(caller),
        _ => false,
    }
}

pub(super) fn constructor<'a>(class: &'a DexClass, prototype: &str) -> Result<&'a DexMethod> {
    let method = class.method("<init>", prototype).ok_or(Error::Framework)?;
    if !method.direct
        || method.access & 0x10000 == 0
        || method.access & !0x11007 != 0
        || method.code_offset.is_none()
    {
        return Err(Bad);
    }
    Ok(method)
}

pub(super) fn check_super(
    symbols: &mut Symbols<'_, '_>,
    at: usize,
    registers: usize,
    parent: &str,
) -> Result<()> {
    let d = symbols.d;
    let op = d.u16(at + 16)?;
    let raw = d.u16(at + 20)?;
    if !matches!(op, 0x1070 | 0x0176)
        || (op == 0x1070 && raw > 15)
        || !inheritance::super_arguments(
            op as u8,
            registers,
            1,
            &[u8::try_from(raw).map_err(|_| Bad)?],
        )
    {
        return Err(Bad);
    }
    let row = symbols.methods.at(d.u16(at + 18)?)?;
    let (name, prototype) = symbols.signature(row)?;
    if symbols.ty(d.u16(row)?)? != parent || name != "<init>" || prototype.descriptor != "()V" {
        return Err(Bad);
    }
    Ok(())
}

impl DexIndex<'_> {
    fn links(&self, package: String, owner: &str) -> Result<ActivityLinks> {
        let path = self.lineage(owner)?;
        let (terminal, local) = path.split_last().ok_or(Error::Launcher)?;
        if local.is_empty()
            || local.len() > inheritance::MAX_BASES + 1
            || !matches!(terminal.as_str(), ACTIVITY | LIST_ACTIVITY)
            || self.find(terminal).is_some()
        {
            return Err(Error::Framework);
        }
        let mut constructors = Vec::with_capacity(local.len());
        let mut initial_field = None;
        for (i, owner) in local.iter().enumerate() {
            let parent = &path[i + 1];
            let class = self.class(owner)?.ok_or(Bad)?;
            let method = constructor(&class, "()V")?;
            if !inheritance::valid_base(owner)
                || class.access & 0x200 != 0
                || if i == 0 {
                    class.access & 0x407 != 1 || method.access & 7 != 1
                } else {
                    class.access & 0x10 != 0
                        || !accessible(owner, &local[i - 1], class.access, false)
                        || !accessible(owner, &local[i - 1], method.access, true)
                }
            {
                return Err(Error::Framework);
            }
            let d = File(&self.parts[class.file - 1]);
            let at = method.code_offset.ok_or(Bad)?;
            let registers = d.u16(at)?;
            if !(1..=MAX_REGISTERS).contains(&registers)
                || d.u16(at + 2)? != 1
                || d.u16(at + 4)? == 0
                || method.code_units < 4
            {
                return Err(Bad);
            }
            let mut work = TEXT;
            let mut symbols = Symbols::checked(&d, &mut work)?;
            check_super(&mut symbols, at, registers, parent)?;
            if i == 0 {
                initial_field = self.initializer(&mut symbols, &class, method, registers)?;
            }
            constructors.push(ConstructorLink {
                owner: owner.clone(),
                file: class.file,
                code_offset: at,
                parent: parent.clone(),
                parent_file: self.find(parent).map(|row| usize::from(row.file) + 1),
            });
        }
        Ok(ActivityLinks {
            package,
            constructors,
            initial_field,
            classes: self.classes(),
            dex_files: self.parts.len(),
            dex_bytes: self.dex_bytes(),
        })
    }

    fn initializer(
        &self,
        symbols: &mut Symbols<'_, '_>,
        class: &DexClass,
        method: &DexMethod,
        registers: usize,
    ) -> Result<Option<InitialField>> {
        let d = symbols.d;
        // Supported shapes after the three-word super invocation:
        //   new-instance, [const/4 null], invoke-direct, iput-object, return-void.
        if !matches!(method.code_units, 11 | 12) {
            return Ok(None);
        }
        let code = method.code_offset.ok_or(Bad)?;
        if d.u16(code + 6)? != 0 {
            return Ok(None);
        }
        let start = code + 16;
        let word = |i: usize| d.u16(start + 2 * i);
        let allocation = word(3)?;
        let call = method.code_units - 6;
        let with_null = call == 6;
        let store = word(call + 3)?;
        if allocation & 255 != 0x22
            || (with_null && word(5)? & 255 != 0x12)
            || word(call)? & 255 != 0x70
            || store & 255 != 0x5b
            || word(call + 5)? != 0x0e
        {
            return Ok(None);
        }
        let dst = allocation >> 8;
        let this = registers - 1;
        let args = word(call + 2)?;
        let count = 1 + usize::from(with_null);
        if dst >= this
            || args & 15 != dst
            || (store >> 8) & 15 != dst
            || store >> 12 != this
            || d.u16(code + 4)? < count
            || word(call)? >> 8 != count << 4
        {
            return Err(Bad);
        }
        if with_null {
            let constant = word(5)?;
            let param = (constant >> 8) & 15;
            if constant >> 12 != 0 {
                return Ok(None);
            }
            if param >= this || param == dst || args >> 4 != param {
                return Err(Bad);
            }
        } else if args != dst {
            return Err(Bad);
        }
        let owner = &class.descriptor;
        let kind = symbols.ty(word(4)?)?;
        let row = symbols.methods.at(word(call + 1)?)?;
        let (name, proto) = symbols.signature(row)?;
        if name != "<init>" || symbols.ty(d.u16(row)?)? != kind {
            return Err(Bad);
        }
        if (!with_null && proto.descriptor != "()V")
            || (with_null && proto.descriptor != "(Ljava/lang/Object;)V")
        {
            return Ok(None);
        }
        let Some(target) = self.class(&kind)? else {
            return Ok(None);
        };
        if !inheritance::valid_base(&kind)
            || target.access & (0x200 | 0x400) != 0
            || !accessible(&kind, owner, target.access, false)
        {
            return Err(Error::Framework);
        }
        let init = constructor(&target, &proto.descriptor)?;
        let offset = init.code_offset.ok_or(Bad)?;
        let callee = File(&self.parts[target.file - 1]);
        if !accessible(&kind, owner, init.access, false)
            || callee.u16(offset + 2)? != count
            || callee.u16(offset)? < count
        {
            return Err(Bad);
        }
        let field = word(call + 4)?;
        let slot = Table::read(d, 80, 8)?.at(field)?;
        if symbols.ty(d.u16(slot)?)? != *owner || symbols.ty(d.u16(slot + 2)?)? != kind {
            return Err(Bad);
        }
        let def = self.find(owner).ok_or(Bad)?.offset(d)?;
        let mut at = d.word(def + 24)?;
        // class() has checked all declarations, including field ownership
        // and flags. A mere external field_id is insufficient here.
        for _ in 0..4 {
            d.leb(&mut at)?;
        }
        for _ in 0..class.static_fields {
            d.leb(&mut at)?;
            d.leb(&mut at)?;
        }
        let mut id = 0;
        for i in 0..class.instance_fields {
            id = next_id(d, &mut at, id, i)?;
            d.leb(&mut at)?;
            if id == field {
                return Ok(Some(InitialField {
                    name: symbols.symbol(d.word(slot + 4)?)?,
                    class: kind,
                    prototype: proto.descriptor,
                    file: target.file,
                    code_offset: offset,
                }));
            }
        }
        Err(Bad)
    }
}

#[cfg(all(test, any(unix, windows)))]
#[test]
#[ignore = "requires original ORBITA_TELEGRAM_X_APK and ORBITA_TELEGRAM_X_1752_APK"]
fn telegram_x_activity_links_by_ranges_without_execution() {
    extern crate std;
    use std::io::{Read, Seek, SeekFrom};
    for (source, expected) in [
        ("ORBITA_TELEGRAM_X_APK", ("Lye5;", 1, "x3", 5)),
        ("ORBITA_TELEGRAM_X_1752_APK", ("Lg0/l;", 1, "v2", 4)),
    ] {
        let path = std::env::var_os(source).unwrap();
        let mut file = std::fs::File::open(path).unwrap();
        let size = file.metadata().unwrap().len() as usize;
        let (mut reads, mut total, mut max) = (0usize, 0usize, 0usize);
        let result = ActivityLinks::read_at(size, |at, out| {
            reads += 1;
            total += out.len();
            max = max.max(out.len());
            file.seek(SeekFrom::Start(at as u64)).ok()?;
            file.read_exact(out).ok()?;
            Some(out.len())
        })
        .unwrap();
        std::println!("{source} {reads} reads {total}/{size} bytes largest={max} {result:?}");
        assert!(max <= 65536 && total < size / 2);
        assert_eq!(result.package, "org.thunderdog.challegram");
        assert_eq!(result.constructors.len(), expected.3);
        let field = result.initial_field.unwrap();
        assert_eq!(
            (field.class.as_str(), field.file, field.name.as_str()),
            (expected.0, expected.1, expected.2)
        );
    }
}
